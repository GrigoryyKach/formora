//! Real encodes. They need `ffmpeg` and `ffprobe` (version 6 or newer) on PATH and are skipped otherwise.
//!
//! The accuracy tests are the acceptance criteria of the trimmer: the first frame of a cut is the frame at `In`
//! (compared by MD5 of the decoded picture, which is possible because the sources and the test cuts are lossless),
//! the number of frames is exactly `Out - In`, and the duration agrees within one frame. They run for 30, 29.97 and
//! 60 fps, for variable frame rate, and for files whose first frame is not at zero.

use formora_lib::ffmpeg::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

fn tools() -> Option<Tools> {
    let t = locate("", &std::env::temp_dir().join("formora-no-ffmpeg"));
    if t.is_none() {
        eprintln!("SKIPPED: ffmpeg (version 6 or newer) not found on PATH");
    }
    t
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("formora-media-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ff(t: &Tools, args: &[&str]) -> String {
    let out = command(&t.ffmpeg).args(["-hide_banner", "-nostdin", "-y", "-loglevel", "error"]).args(args).output().unwrap();
    assert!(out.status.success(), "ffmpeg {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// MD5 of the decoded video frame with display index `n` (the whole picture, as the decoder returns it).
fn frame_md5(t: &Tools, file: &Path, n: usize) -> String {
    let vf = format!("select=eq(n\\,{n})");
    let out = ff(t, &["-i", file.to_str().unwrap(), "-map", "0:v:0", "-vf", &vf, "-frames:v", "1", "-fps_mode", "passthrough", "-f", "framemd5", "-"]);
    out.lines().find(|l| !l.starts_with('#') && !l.trim().is_empty()).and_then(|l| l.rsplit(',').next()).unwrap_or("").trim().to_string()
}

fn frame_count(t: &Tools, file: &Path) -> usize {
    let out = command(&t.ffprobe).args(["-v", "error", "-count_frames", "-select_streams", "v:0", "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"]).arg(file).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().trim_end_matches(',').parse().unwrap_or(0)
}

struct Case {
    name: &'static str,
    /// Arguments after `-f lavfi -i testsrc2=...` that produce the file; the last one is the output name.
    rate: &'static str,
    vf: Option<&'static str>,
    ext: &'static str,
    extra: &'static [&'static str],
}

const CASES: &[Case] = &[
    Case { name: "cfr30", rate: "30", vf: None, ext: "mp4", extra: &[] },
    Case { name: "ntsc2997", rate: "30000/1001", vf: None, ext: "mp4", extra: &[] },
    Case { name: "cfr60", rate: "60", vf: None, ext: "mp4", extra: &[] },
    // Frame times wander between 16 and 50 ms, like a phone recording.
    Case { name: "vfr", rate: "30", vf: Some("settb=1/1000,setpts=N*33+14*sin(N)"), ext: "mkv", extra: &["-fps_mode", "passthrough", "-enc_time_base", "1/1000"] },
    // MPEG-TS starts at 1.4 s, Matroska here at 3 s: the first frame is not at time zero.
    Case { name: "ts_start", rate: "30", vf: None, ext: "ts", extra: &[] },
    Case { name: "mkv_offset", rate: "25", vf: None, ext: "mkv", extra: &["-output_ts_offset", "3"] },
];

fn make_source(t: &Tools, dir: &Path, c: &Case) -> PathBuf {
    let out = dir.join(format!("{}.{}", c.name, c.ext));
    let src = format!("testsrc2=size=320x240:rate={}:duration=6", c.rate);
    let mut args: Vec<&str> = vec!["-f", "lavfi", "-i", &src];
    if let Some(vf) = c.vf {
        args.extend(["-vf", vf]);
    }
    // Lossless H.264 with B-frames and a key frame every 25: the cuts below start between key frames.
    args.extend(["-c:v", "libx264", "-crf", "0", "-g", "25", "-bf", "2", "-pix_fmt", "yuv420p"]);
    args.extend(c.extra);
    args.push(out.to_str().unwrap());
    ff(t, &args);
    out
}

struct Cut {
    in_ui: f64,
    out_ui: f64,
    first: usize,
    count: usize,
}

fn plan_cut(src_probe: &Probe, idx: &FrameIndex, first: usize, count: usize) -> Cut {
    // Media time = file time minus the start of the file, as the editor sends it.
    Cut { in_ui: idx.times[first] - src_probe.start_time, out_ui: idx.times[first + count] - src_probe.start_time, first, count }
}

fn run_cut(t: &Tools, src: &Path, dst: &Path, probe: &Probe, cut: &Cut, fast: bool, key: Option<f64>) {
    let spec = MediaSpec { format: "mp4".into(), cut_in: Some(cut.in_ui), cut_out: Some(cut.out_ui), fast, keyframe: key, crf: Some(0), ..Default::default() };
    let plan = build_plan(src, dst, probe, &spec, true, dst.parent().unwrap());
    let cancel = AtomicBool::new(false);
    let pid = AtomicU32::new(0);
    run_plan(t, &plan, &cancel, &pid, &mut |_| {}).unwrap_or_else(|e| panic!("cut failed: {e:?}\nargs: {:?}", plan.steps[0].args));
}

#[test]
fn exact_cut_is_frame_accurate_for_every_frame_rate_case() {
    let Some(t) = tools() else { return };
    let dir = scratch("exact");
    let mut report = Vec::new();
    for c in CASES {
        let src = make_source(&t, &dir, c);
        let probe = probe(&t, &src).unwrap();
        let idx = frame_index(&t, &src).unwrap();
        let total = idx.times.len();
        assert!(total > 120, "{}: {} frames", c.name, total);
        let v = probe.video.clone().unwrap();
        assert_eq!(idx.is_variable(), c.name == "vfr", "{}: variable frame rate detection from the frame times", c.name);
        if c.name == "ts_start" {
            assert!(probe.start_time > 1.0, "mpegts starts late, got {}", probe.start_time);
        }
        if c.name == "mkv_offset" {
            assert!(probe.start_time > 2.5, "offset mkv starts late, got {}", probe.start_time);
        }
        // Several cuts per source: from a key frame, just after one, just before one, and near the end.
        for (first, count) in [(47usize, 60usize), (50, 7), (24, 40), (total - 40, 30), (3, 90)] {
            let cut = plan_cut(&probe, &idx, first, count);
            let dst = dir.join(format!("{}-{}-{}.mp4", c.name, first, count));
            run_cut(&t, &src, &dst, &probe, &cut, false, None);

            let got = frame_count(&t, &dst);
            assert_eq!(got, count, "{} cut {first}+{count}: frame count", c.name);
            let want_first = frame_md5(&t, &src, cut.first);
            assert_eq!(frame_md5(&t, &dst, 0), want_first, "{} cut {first}+{count}: first frame is not the frame at In", c.name);
            let want_last = frame_md5(&t, &src, cut.first + cut.count - 1);
            assert_eq!(frame_md5(&t, &dst, count - 1), want_last, "{} cut {first}+{count}: last frame", c.name);

            let out_probe = formora_lib::ffmpeg::probe(&t, &dst).unwrap();
            let frame = 1.0 / v.fps.max(1.0);
            let want = cut.out_ui - cut.in_ui;
            assert!((out_probe.duration - want).abs() <= frame + 0.002, "{} cut {first}+{count}: duration {} vs {}", c.name, out_probe.duration, want);
            if first == 47 {
                report.push(format!("{:<11} fps {:>7.3} start {:>5.3}  frames {got}/{count}  first frame identical  duration {:.3} vs {:.3}", c.name, v.fps, probe.start_time, out_probe.duration, want));
            }
        }
    }
    eprintln!("ACCURACY\n{}", report.join("\n"));
}

#[test]
fn fast_cut_starts_exactly_on_the_reported_key_frame() {
    let Some(t) = tools() else { return };
    let dir = scratch("fast");
    let src = make_source(&t, &dir, &CASES[0]);
    let probe = probe(&t, &src).unwrap();
    let idx = frame_index(&t, &src).unwrap();
    assert!(idx.keys.len() >= 5 && idx.keys[1] > idx.keys[0]);
    // In is a frame in the middle of a GOP.
    let cut = plan_cut(&probe, &idx, 57, 40);
    let key = keyframe_at_or_before(&idx.keys, idx.times[57]).unwrap();
    assert!(key < idx.times[57]);
    let key_ui = key - probe.start_time;
    let dst = dir.join("fast.mp4");
    run_cut(&t, &src, &dst, &probe, &cut, true, Some(key_ui));
    let key_index = idx.times.iter().position(|x| (*x - key).abs() < 1e-6).unwrap();
    assert_eq!(frame_md5(&t, &dst, 0), frame_md5(&t, &src, key_index), "a fast cut begins on the key frame that was announced");
    // The result ends where Out says, within a frame.
    let n = frame_count(&t, &dst);
    assert!((n as i64 - (57 + 40 - key_index) as i64).abs() <= 1, "frames {n}");
}

#[test]
fn conversions_to_every_target() {
    let Some(t) = tools() else { return };
    let dir = scratch("convert");
    let clip = dir.join("clip.mkv");
    ff(&t, &["-f", "lavfi", "-i", "testsrc2=size=160x120:rate=25:duration=2", "-f", "lavfi", "-i", "sine=frequency=440:duration=2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", clip.to_str().unwrap()]);
    let probe = probe(&t, &clip).unwrap();
    let cancel = AtomicBool::new(false);
    let pid = AtomicU32::new(0);
    for fmt in ["mp4", "webm", "mkv", "mov", "gif", "mp3", "m4a", "wav", "flac"] {
        let dst = dir.join(format!("out.{fmt}.part"));
        let spec = MediaSpec { format: fmt.into(), ..Default::default() };
        let plan = build_plan(&clip, &dst, &probe, &spec, true, &dir);
        let mut last = 0.0;
        run_plan(&t, &plan, &cancel, &pid, &mut |p| last = p).unwrap_or_else(|e| panic!("{fmt}: {e:?}\n{:?}", plan.steps));
        assert!(dst.exists() && std::fs::metadata(&dst).unwrap().len() > 500, "{fmt}: no output");
        assert!(last > 0.0, "{fmt}: progress was reported");
        for tmp in &plan.temp {
            let _ = std::fs::remove_file(tmp);
        }
        let out = formora_lib::ffmpeg::probe(&t, &dst).unwrap_or_else(|e| panic!("{fmt}: output does not probe: {e}"));
        assert!((out.duration - 2.0).abs() < 0.2, "{fmt}: duration {}", out.duration);
        let video = !matches!(fmt, "mp3" | "m4a" | "wav" | "flac");
        assert_eq!(out.video.is_some(), video, "{fmt}");
        if matches!(fmt, "mp4" | "webm" | "mkv" | "mov") {
            assert!(out.audio.is_some(), "{fmt}: audio kept");
        }
        if fmt == "gif" {
            assert_eq!(out.video.unwrap().codec, "gif");
        }
    }
}

#[test]
fn mkv_with_h264_to_mp4_is_copied_not_encoded() {
    let Some(t) = tools() else { return };
    let dir = scratch("copy");
    let clip = dir.join("clip.mkv");
    ff(&t, &["-f", "lavfi", "-i", "testsrc2=size=160x120:rate=25:duration=2", "-f", "lavfi", "-i", "sine=duration=2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", clip.to_str().unwrap()]);
    let probe = probe(&t, &clip).unwrap();
    let dst = dir.join("clip.mp4.part");
    let plan = build_plan(&clip, &dst, &probe, &MediaSpec { format: "mp4".into(), ..Default::default() }, true, &dir);
    assert!(plan.copy);
    run_plan(&t, &plan, &AtomicBool::new(false), &AtomicU32::new(0), &mut |_| {}).unwrap();
    let a = frame_md5(&t, &clip, 10);
    assert_eq!(frame_md5(&t, &dst, 10), a, "stream copy leaves the picture untouched");
}

#[test]
fn a_failed_copy_is_reported_and_cancel_stops_the_process() {
    let Some(t) = tools() else { return };
    let dir = scratch("cancel");
    // An input that is not media: the error tail comes back.
    let bad = dir.join("bad.mp4");
    std::fs::write(&bad, b"not a video").unwrap();
    let step = Step { args: ["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-i", bad.to_str().unwrap(), "-f", "null", "-"].iter().map(|s| s.to_string()).collect(), secs: 1.0 };
    let err = run_step(&t, &step, &AtomicBool::new(false), &AtomicU32::new(0), &mut |_| {}).unwrap_err();
    assert!(matches!(err, RunError::Failed { .. }) && !err.message().is_empty());

    // A long encode, cancelled from another thread.
    let long = Step {
        args: ["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-progress", "pipe:1", "-nostats", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=600", "-c:v", "libx264", "-preset", "veryslow", "-f", "null", "-"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        secs: 600.0,
    };
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let pid = std::sync::Arc::new(AtomicU32::new(0));
    let (c2, p2) = (cancel.clone(), pid.clone());
    let tools2 = t.clone();
    let h = std::thread::spawn(move || run_step(&tools2, &long, &c2, &p2, &mut |_| {}));
    // wait for the child to exist, then cancel
    let started = std::time::Instant::now();
    while pid.load(Ordering::SeqCst) == 0 && started.elapsed().as_secs() < 10 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let child = pid.load(Ordering::SeqCst);
    assert!(child != 0, "ffmpeg started");
    std::thread::sleep(std::time::Duration::from_millis(400));
    cancel.store(true, Ordering::SeqCst);
    kill_pid(child);
    let res = h.join().unwrap();
    assert!(matches!(res, Err(RunError::Cancelled)), "{res:?}");
    assert!(started.elapsed().as_secs() < 8, "the encode stopped quickly");
    // the process is really gone
    #[cfg(windows)]
    {
        let out = Command::new("tasklist").args(["/FI", &format!("PID eq {child}"), "/NH"]).output().unwrap();
        assert!(!String::from_utf8_lossy(&out.stdout).contains("ffmpeg"), "ffmpeg is still running");
    }
}

#[test]
fn picture_files_through_ffmpeg() {
    let Some(t) = tools() else { return };
    let encoders = ff(&t, &["-encoders"]);
    let dir = scratch("pics");
    let png = dir.join("a.png");
    ff(&t, &["-f", "lavfi", "-i", "testsrc2=size=64x48:rate=1:duration=1", "-frames:v", "1", png.to_str().unwrap()]);
    if encoders.contains("libaom-av1") {
        let avif = dir.join("a.avif.part");
        let a = image_args(&png, &avif, "avif");
        let step = Step { args: a, secs: 1.0 };
        run_step(&t, &step, &AtomicBool::new(false), &AtomicU32::new(0), &mut |_| {}).unwrap_or_else(|e| panic!("avif: {e:?}"));
        assert!(std::fs::metadata(&avif).unwrap().len() > 100);
        // and back to a PNG
        let back = dir.join("back.png");
        let avif_final = dir.join("a.avif");
        std::fs::rename(&avif, &avif_final).unwrap();
        let step = Step { args: image_args(&avif_final, &back, "png"), secs: 1.0 };
        run_step(&t, &step, &AtomicBool::new(false), &AtomicU32::new(0), &mut |_| {}).unwrap_or_else(|e| panic!("avif back: {e:?}"));
        assert!(back.exists());
    } else {
        eprintln!("SKIPPED avif: this ffmpeg has no libaom-av1");
    }
}

/// MD5 of the first audio track as stored (packets), whatever the container.
fn audio_md5(t: &Tools, file: &Path) -> String {
    ff(t, &["-i", file.to_str().unwrap(), "-map", "0:a:0", "-c", "copy", "-f", "md5", "-"]).trim().to_string()
}

#[test]
fn extracting_audio_copies_the_track_into_the_right_container() {
    let Some(t) = tools() else { return };
    let dir = scratch("extract");
    let cancel = AtomicBool::new(false);
    let pid = AtomicU32::new(0);
    // (video container, audio encoder, codec name reported by ffprobe)
    let cases: &[(&str, &[&str], &str)] = &[
        ("mp4", &["-c:a", "aac"], "aac"),
        ("mkv", &["-c:a", "libmp3lame"], "mp3"),
        ("webm", &["-c:a", "libopus"], "opus"),
        ("webm", &["-c:a", "libvorbis"], "vorbis"),
        ("mkv", &["-c:a", "flac"], "flac"),
        ("mov", &["-c:a", "pcm_s16le"], "pcm_s16le"),
        ("mkv", &["-c:a", "ac3"], "ac3"),
    ];
    for (i, (container, enc, codec)) in cases.iter().enumerate() {
        let clip = dir.join(format!("clip{i}.{container}"));
        let vcodec: &[&str] = if *container == "webm" { &["-c:v", "libvpx-vp9", "-b:v", "200k"] } else { &["-c:v", "libx264", "-pix_fmt", "yuv420p"] };
        let mut args = vec!["-f", "lavfi", "-i", "testsrc2=size=160x120:rate=25:duration=2", "-f", "lavfi", "-i", "sine=frequency=440:duration=2"];
        args.extend(vcodec);
        args.extend(*enc);
        args.push(clip.to_str().unwrap());
        ff(&t, &args);
        let probe = probe(&t, &clip).unwrap();
        let reported = probe.audio.as_ref().unwrap().codec.clone();
        assert_eq!(&reported, codec);
        let ext = extract_ext(&reported);
        let dst = dir.join(format!("out{i}.{ext}.part"));
        let spec = MediaSpec { format: ext.into(), ..Default::default() };
        let plan = build_plan(&clip, &dst, &probe, &spec, true, &dir);
        assert!(plan.steps[0].args.windows(2).any(|w| w[0] == "-c:a" && w[1] == "copy"), "{codec}: not copied");
        run_plan(&t, &plan, &cancel, &pid, &mut |_| {}).unwrap_or_else(|e| panic!("{codec} -> {ext}: {e:?}"));
        let out = formora_lib::ffmpeg::probe(&t, &dst).unwrap();
        assert!(out.video.is_none(), "{codec}: no picture");
        assert_eq!(out.audio.as_ref().unwrap().codec, reported, "{codec}: same codec");
        assert_eq!(audio_md5(&t, &dst), audio_md5(&t, &clip), "{codec} -> .{ext}: the audio is bit for bit the same");
    }
}

#[test]
fn a_video_without_sound_has_no_audio_track_to_extract() {
    let Some(t) = tools() else { return };
    let dir = scratch("silent");
    let clip = dir.join("mute.mp4");
    ff(&t, &["-f", "lavfi", "-i", "testsrc2=size=160x120:rate=25:duration=1", "-c:v", "libx264", "-pix_fmt", "yuv420p", clip.to_str().unwrap()]);
    assert!(probe(&t, &clip).unwrap().audio.is_none());
}
