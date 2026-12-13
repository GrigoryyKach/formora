//! Logic without a window or ffmpeg: settings, formats and names, command lines, probe parsing, picture edits,
//! the menu trigger.
use formora_lib::config::{marker_language, read_text, valid_repo, write_atomic, Config};
use formora_lib::ffmpeg::*;
use formora_lib::formats::*;
use formora_lib::imaging::*;
use formora_lib::trigger::*;
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("formora-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

// ───────────── settings ─────────────

#[test]
fn atomic_write_replaces_and_leaves_no_temp_file() {
    let d = scratch("atomic");
    let f = d.join("config.json");
    write_atomic(&f, "{\"a\":1}").unwrap();
    write_atomic(&f, "{\"a\":2}").unwrap();
    assert_eq!(read_text(&f).unwrap(), "{\"a\":2}");
    assert!(!d.join("config.json.tmp").exists());
}

#[test]
fn reads_files_with_a_byte_order_mark_and_the_language_marker() {
    let d = scratch("bom");
    std::fs::write(d.join(".nimvoro.json"), b"\xEF\xBB\xBF{\"language\":\"uk\"}").unwrap();
    assert_eq!(marker_language(&d).as_deref(), Some("uk"));
    std::fs::write(d.join(".nimvoro.json"), b"{\"language\":\"de\"}").unwrap();
    assert_eq!(marker_language(&d), None);
    assert!(valid_repo("GrigoryyKach/formora"));
    assert!(!valid_repo("a/b/c") && !valid_repo("../x") && !valid_repo("a"));
}

#[test]
fn config_defaults_and_sanitising() {
    let c = Config::parse("{}");
    assert!(c.autostart && c.trigger == "ctrl" && c.jpg_quality == 90 && c.webp_quality == 85 && c.mp3_kbps == 192 && c.h264_crf == 20 && c.concurrency == 2);
    assert!(!c.over_fullscreen && c.excluded.is_empty() && c.language.is_none());
    let c = Config::parse(r#"{"trigger":"win","theme":"pink","concurrency":9,"jpgQuality":0,"excluded":[" Photoshop.EXE ",""],"language":"de"}"#);
    assert_eq!((c.trigger.as_str(), c.theme.as_str(), c.concurrency, c.jpg_quality), ("ctrl", "system", 4, 1));
    assert_eq!(c.excluded, vec!["photoshop.exe"]);
    assert!(c.language.is_none());
    // A broken file falls back to the defaults.
    assert_eq!(Config::parse("not json"), Config::default());
}

// ───────────── formats and names ─────────────

#[test]
fn targets_depend_on_the_kind_and_skip_the_own_format() {
    let t = targets_for(&[p("a.png")]);
    assert_eq!(t, vec!["jpg", "webp", "bmp", "tiff", "ico", "avif", "pdf"]);
    // jpeg is the same format as jpg
    assert!(!targets_for(&[p("a.JPEG")]).contains(&"jpg"));
    let v = targets_for(&[p("clip.mkv")]);
    assert_eq!(v, vec!["mp4", "webm", "mov", "gif", "audio", "mp3", "m4a", "wav", "flac"]);
    assert_eq!(targets_for(&[p("s.flac")]), vec!["mp3", "wav", "ogg", "opus", "m4a"]);
}

#[test]
fn targets_for_several_files() {
    // Same kind, different formats: nothing is left out unless every file already has it.
    let t = targets_for(&[p("a.png"), p("b.jpg")]);
    assert!(t.contains(&"png") && t.contains(&"jpg") && t.contains(&"webp"));
    assert!(!targets_for(&[p("a.png"), p("b.png")]).contains(&"png"));
    // Video + audio: only what both can produce.
    let mixed = targets_for(&[p("a.mp4"), p("b.wav")]);
    assert_eq!(mixed, vec!["mp3", "m4a", "wav", "flac"]);
    // Picture + video have nothing in common; an unknown file gives nothing.
    assert!(targets_for(&[p("a.png"), p("b.mp4")]).is_empty());
    assert!(targets_for(&[p("notes.txt")]).is_empty());
    assert!(targets_for(&[]).is_empty());
}

#[test]
fn edit_actions_by_selection() {
    assert_eq!(edits_for(&[p("a.png")]), vec!["crop", "resize", "compress"]);
    assert_eq!(edits_for(&[p("a.mp4")]), vec!["trim", "crop", "compress", "gif"]);
    assert_eq!(edits_for(&[p("a.mp3")]), vec!["trim"]);
    assert_eq!(edits_for(&[p("a.png"), p("b.png")]), vec!["resize", "compress"]);
    assert_eq!(edits_for(&[p("a.mp4"), p("b.mp4")]), vec!["compress"]);
    assert!(edits_for(&[p("a.png"), p("b.mp4")]).is_empty());
}

#[test]
fn output_names_never_overwrite() {
    let d = scratch("names");
    let src = d.join("photo.png");
    std::fs::write(&src, b"x").unwrap();
    let none = HashSet::new();
    assert_eq!(convert_output(&src, "webp", &none), d.join("photo.webp"));
    std::fs::write(d.join("photo.webp"), b"x").unwrap();
    assert_eq!(convert_output(&src, "webp", &none), d.join("photo (1).webp"));
    std::fs::write(d.join("photo (1).webp"), b"x").unwrap();
    assert_eq!(convert_output(&src, "webp", &none), d.join("photo (2).webp"));
    // Reserved by a job that has not written yet, or a leftover .part file.
    let mut reserved = HashSet::new();
    reserved.insert(d.join("photo (2).webp"));
    assert_eq!(convert_output(&src, "webp", &reserved), d.join("photo (3).webp"));
    std::fs::write(d.join("photo.jpg.part"), b"x").unwrap();
    assert_eq!(convert_output(&src, "jpg", &none), d.join("photo (1).jpg"));
    // The editor's name.
    assert_eq!(edit_output(&src, "png", &none), d.join("photo_edit.png"));
    std::fs::write(d.join("photo_edit.png"), b"x").unwrap();
    assert_eq!(edit_output(&src, "png", &none), d.join("photo_edit (1).png"));
    assert_eq!(part_path(&d.join("a.mp4")), d.join("a.mp4.part"));
}

// ───────────── ffmpeg: version, probe, frames ─────────────

#[test]
fn ffmpeg_version_banner() {
    assert_eq!(parse_version("ffmpeg version 9.0.2-full_build-www.gyan.dev Copyright"), Some((9, 0)));
    assert_eq!(parse_version("ffmpeg version 6.1.1-3ubuntu5 Copyright"), Some((6, 1)));
    assert!(version_ok("ffmpeg version n7.0.1 Copyright"));
    assert!(version_ok("ffmpeg version N-129927-g09108af8f4-20261212 Copyright"));
    assert!(!version_ok("ffmpeg version 4.4.2 Copyright"));
    assert!(!version_ok("something else"));
}

#[test]
fn rates() {
    assert!((parse_rate("30000/1001") - 29.97).abs() < 0.001);
    assert_eq!(parse_rate("25/1"), 25.0);
    assert_eq!(parse_rate("0/0"), 0.0);
    assert_eq!(parse_rate(""), 0.0);
}

const PROBE_CFR: &str = r#"{"streams":[
 {"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p","width":1920,"height":1080,"r_frame_rate":"30000/1001","avg_frame_rate":"30000/1001","start_time":"1.400000","nb_frames":"300"},
 {"codec_type":"audio","codec_name":"aac","sample_rate":"48000","channels":2}],
 "format":{"format_name":"mpegts","start_time":"1.400000","duration":"10.010000"}}"#;

#[test]
fn probe_constant_frame_rate_and_start_time() {
    let pr = parse_probe(PROBE_CFR).unwrap();
    assert_eq!(pr.start_time, 1.4);
    assert!((pr.duration - 10.01).abs() < 1e-9);
    let v = pr.video.unwrap();
    assert!(!v.vfr);
    assert!((v.fps - 29.97).abs() < 0.001);
    assert_eq!((v.width, v.height, v.rotation), (1920, 1080, 0));
    assert_eq!(v.nb_frames, Some(300));
    assert_eq!(pr.audio.unwrap().sample_rate, 48000);
}

#[test]
fn probe_variable_frame_rate_and_rotation() {
    let j = r#"{"streams":[{"codec_type":"video","codec_name":"h264","width":1920,"height":1080,"r_frame_rate":"90000/1","avg_frame_rate":"2400000/83333",
        "side_data_list":[{"side_data_type":"Display Matrix","rotation":-90}]}],"format":{"duration":"5.0","format_name":"mov,mp4"}}"#;
    let v = parse_probe(j).unwrap().video.unwrap();
    assert!(v.vfr);
    assert!((v.fps - 28.8).abs() < 0.01, "average rate is used for variable rate, got {}", v.fps);
    assert_eq!(v.rotation, 90);
    assert_eq!((v.width, v.height), (1080, 1920));
}

#[test]
fn probe_ignores_cover_art_and_rejects_empty() {
    let j = r#"{"streams":[{"codec_type":"video","codec_name":"mjpeg","width":500,"height":500,"disposition":{"attached_pic":1}},{"codec_type":"audio","codec_name":"mp3","sample_rate":"44100","channels":2}],"format":{"duration":"200.5"}}"#;
    let pr = parse_probe(j).unwrap();
    assert!(pr.video.is_none() && pr.audio.is_some());
    assert!(parse_probe(r#"{"streams":[],"format":{}}"#).is_err());
}

#[test]
fn packets_give_frame_times_and_key_frames() {
    let idx = parse_packets("0.000000,K__\n0.066667,___\n0.033333,___\nN/A,___\n0.100000,K_\n,\n");
    assert_eq!(idx.times, vec![0.0, 0.033333, 0.066667, 0.1]);
    assert_eq!(idx.keys, vec![0.0, 0.1]);
    assert_eq!(frame_at(&idx.times, 0.05), 1);
    assert_eq!(frame_at(&idx.times, 0.066667), 2);
    assert_eq!(frame_at(&idx.times, -1.0), 0);
    assert!((frame_duration(&idx.times, 1, 1.0) - 0.033334).abs() < 1e-6);
    assert!((frame_duration(&idx.times, 3, 1.0) - 0.033333).abs() < 1e-6);
}

#[test]
fn fast_cut_starts_on_the_previous_key_frame() {
    let keys = [0.0, 2.4, 4.8, 7.2];
    assert_eq!(keyframe_at_or_before(&keys, 5.0), Some(4.8));
    assert_eq!(keyframe_at_or_before(&keys, 4.8), Some(4.8));
    assert_eq!(keyframe_at_or_before(&keys, 4.7), Some(2.4));
    assert_eq!(keyframe_at_or_before(&keys, 100.0), Some(7.2));
    assert_eq!(keyframe_at_or_before(&[1.0], 0.5), None);
}

#[test]
fn progress_lines() {
    assert_eq!(parse_progress_line("out_time_us=1500000"), Some(Progress::Time(1.5)));
    assert_eq!(parse_progress_line("out_time_ms=2500000"), Some(Progress::Time(2.5)));
    assert_eq!(parse_progress_line("out_time=00:01:02.500000"), Some(Progress::Time(62.5)));
    assert_eq!(parse_progress_line("progress=end"), Some(Progress::End));
    assert_eq!(parse_progress_line("progress=continue"), None);
    assert_eq!(parse_progress_line("frame=12"), None);
    assert_eq!(parse_progress_line("out_time_us=-9223372036854775807"), Some(Progress::Time(0.0)));
    assert_eq!(parse_progress_line("out_time=N/A"), None);
    assert_eq!(tail_lines("a\n\nb\nc\nd\n", 2), "c\nd");
}

#[test]
fn seconds_are_plain_decimals() {
    assert_eq!(secs(1.0), "1");
    assert_eq!(secs(0.0334), "0.0334");
    assert_eq!(secs(62.123456789), "62.123457");
    assert_eq!(secs(-3.0), "0");
    assert_eq!(secs(1e-9), "0");
}

// ───────────── ffmpeg: command lines ─────────────

fn probe_h264_aac() -> Probe {
    let mut p = parse_probe(PROBE_CFR).unwrap();
    p.format_name = "mov,mp4,m4a,3gp,3g2,mj2".into();
    p
}

fn plan(spec: &MediaSpec, probe: &Probe, allow_copy: bool) -> Plan {
    build_plan(Path::new("in.mkv"), Path::new("out.mp4.part"), probe, spec, allow_copy, Path::new("tmp"))
}

fn has(a: &[String], pair: &[&str]) -> bool {
    a.windows(pair.len()).any(|w| w.iter().zip(pair).all(|(x, y)| x == y))
}

fn idx(a: &[String], s: &str) -> usize {
    a.iter().position(|x| x == s).unwrap_or_else(|| panic!("{s} not in {a:?}"))
}

#[test]
fn mkv_with_h264_and_aac_to_mp4_is_a_copy() {
    let spec = MediaSpec { format: "mp4".into(), ..Default::default() };
    let pl = plan(&spec, &probe_h264_aac(), true);
    let a = &pl.steps[0].args;
    assert!(pl.copy);
    assert!(has(a, &["-c:v", "copy"]) && has(a, &["-c:a", "copy"]));
    assert!(has(a, &["-f", "mp4"]) && a.last().unwrap() == "out.mp4.part");
    assert!(!a.contains(&"-ss".to_string()));
    // Without copy the same file is encoded.
    let a = &plan(&spec, &probe_h264_aac(), false).steps[0].args;
    assert!(has(a, &["-c:v", "libx264"]) && has(a, &["-crf", "20"]) && has(a, &["-preset", "veryfast"]) && has(a, &["-c:a", "aac"]));
}

#[test]
fn other_codecs_are_encoded() {
    let mut pr = probe_h264_aac();
    pr.video.as_mut().unwrap().codec = "hevc".into();
    let a = &plan(&MediaSpec { format: "mp4".into(), ..Default::default() }, &pr, true).steps[0].args;
    assert!(has(a, &["-c:v", "libx264"]));
    let a = &plan(&MediaSpec { format: "webm".into(), ..Default::default() }, &probe_h264_aac(), true).steps[0].args;
    assert!(has(a, &["-c:v", "libvpx-vp9"]) && has(a, &["-c:a", "libopus"]) && has(a, &["-f", "webm"]));
    // mkv takes anything as it is.
    let a = &plan(&MediaSpec { format: "mkv".into(), ..Default::default() }, &pr, true).steps[0].args;
    assert!(has(a, &["-c:v", "copy"]) && has(a, &["-f", "matroska"]));
}

#[test]
fn audio_targets_drop_the_picture() {
    let a = &plan(&MediaSpec { format: "mp3".into(), mp3_kbps: Some(256), ..Default::default() }, &probe_h264_aac(), true).steps[0].args;
    assert!(a.contains(&"-vn".to_string()) && has(a, &["-c:a", "libmp3lame"]) && has(a, &["-b:a", "256k"]) && has(a, &["-f", "mp3"]));
    // aac -> m4a does not need re-encoding
    let a = &plan(&MediaSpec { format: "m4a".into(), ..Default::default() }, &probe_h264_aac(), true).steps[0].args;
    assert!(has(a, &["-c:a", "copy"]) && has(a, &["-f", "ipod"]));
    let a = &plan(&MediaSpec { format: "wav".into(), ..Default::default() }, &probe_h264_aac(), true).steps[0].args;
    assert!(has(a, &["-c:a", "pcm_s16le"]));
}

#[test]
fn exact_cut_seeks_on_the_input_and_limits_the_output() {
    let spec = MediaSpec { format: "mp4".into(), cut_in: Some(2.5), cut_out: Some(7.0), fast: false, ..Default::default() };
    let pl = plan(&spec, &probe_h264_aac(), true);
    let a = &pl.steps[0].args;
    // -ss before -i (input seek, decoded up to the frame), -t after it (output duration)
    assert!(idx(a, "-ss") < idx(a, "-i") && idx(a, "-i") < idx(a, "-t"));
    assert_eq!(a[idx(a, "-ss") + 1], "2.499");
    assert_eq!(a[idx(a, "-t") + 1], "4.5");
    assert!(has(a, &["-c:v", "libx264"]) && has(a, &["-c:a", "aac"]));
    assert!(has(a, &["-avoid_negative_ts", "make_zero"]) && has(a, &["-fps_mode", "passthrough"]));
    assert!(!pl.copy);
    assert_eq!(pl.steps[0].secs, 4.5);
    // A cut that starts at zero needs no seek.
    let a = &plan(&MediaSpec { cut_in: Some(0.0), cut_out: Some(3.0), ..spec.clone() }, &probe_h264_aac(), true).steps[0].args;
    assert!(!a.contains(&"-ss".to_string()) && a[idx(a, "-t") + 1] == "3");
}

#[test]
fn fast_cut_copies_from_the_key_frame() {
    let spec = MediaSpec { format: "mp4".into(), cut_in: Some(5.0), cut_out: Some(9.0), fast: true, keyframe: Some(4.8), ..Default::default() };
    let pl = plan(&spec, &probe_h264_aac(), true);
    let a = &pl.steps[0].args;
    assert!(pl.copy);
    assert_eq!(a[idx(a, "-ss") + 1], "4.8");
    assert_eq!(a[idx(a, "-t") + 1], "4.2");
    assert!(has(a, &["-c:v", "copy"]) && has(a, &["-c:a", "copy"]));
}

#[test]
fn crop_scale_mute_and_gif() {
    let spec = MediaSpec { format: "mp4".into(), crop: Some([11, 21, 641, 361]), max_height: Some(720), mute: true, crf: Some(28), ..Default::default() };
    let a = &plan(&spec, &probe_h264_aac(), true).steps[0].args;
    let vf = &a[idx(a, "-vf") + 1];
    assert_eq!(vf, "crop=640:360:11:21,scale=-2:'min(720,ih)'");
    assert!(a.contains(&"-an".to_string()) && !a.contains(&"-c:a".to_string()) && has(a, &["-crf", "28"]));
    let gif = MediaSpec { format: "gif".into(), cut_in: Some(1.0), cut_out: Some(3.0), ..Default::default() };
    let pl = plan(&gif, &probe_h264_aac(), true);
    assert_eq!(pl.steps.len(), 2, "two passes: palette, then the picture");
    assert_eq!(pl.temp.len(), 1);
    let (p1, p2) = (&pl.steps[0].args, &pl.steps[1].args);
    assert!(p1[idx(p1, "-vf") + 1].contains("fps=15") && p1[idx(p1, "-vf") + 1].contains("scale='min(480,iw)':-2") && p1[idx(p1, "-vf") + 1].contains("palettegen"));
    assert!(p2.iter().any(|x| x.contains("paletteuse")) && has(p2, &["-loop", "0"]) && has(p2, &["-f", "gif"]));
    // -t is an output option in both passes: it comes after the last -i
    let last_i = p2.iter().rposition(|x| x == "-i").unwrap();
    assert!(idx(p2, "-t") > last_i);
}

#[test]
fn heic_and_avif_go_through_ffmpeg() {
    let a = image_args(Path::new("a.heic"), Path::new("t.png"), "png");
    assert!(has(&a, &["-frames:v", "1"]) && has(&a, &["-c:v", "png"]));
    let a = image_args(Path::new("a.png"), Path::new("o.avif.part"), "avif");
    assert!(has(&a, &["-c:v", "libaom-av1"]) && has(&a, &["-f", "avif"]));
}

// ───────────── pictures ─────────────

fn test_image(w: u32, h: u32) -> DynamicImage {
    // Every pixel is unique enough to tell where it came from: red = x, green = y.
    DynamicImage::ImageRgba8(RgbaImage::from_fn(w, h, |x, y| Rgba([x as u8, y as u8, 7, 255])))
}

#[test]
fn crop_uses_fractions_of_the_transformed_picture() {
    let img = test_image(100, 50);
    let out = apply_edits(&img, &PhotoSpec { crop: Some([0.1, 0.2, 0.5, 0.5]), ..Default::default() });
    assert_eq!(out.dimensions(), (50, 25));
    assert_eq!(out.get_pixel(0, 0).0[..2], [10, 10]);
    assert_eq!(crop_rect([0.0, 0.0, 2.0, 2.0], 10, 10), (0, 0, 10, 10));
    assert_eq!(crop_rect([0.99999, 0.99999, 0.5, 0.5], 10, 10), (9, 9, 1, 1));
}

#[test]
fn turns_and_flips() {
    let img = test_image(40, 20);
    let r = apply_edits(&img, &PhotoSpec { turns: 1, ..Default::default() });
    assert_eq!(r.dimensions(), (20, 40));
    // clockwise: the top-left pixel moves to the top-right corner
    assert_eq!(r.get_pixel(19, 0).0[..2], [0, 0]);
    let r = apply_edits(&img, &PhotoSpec { turns: 3, ..Default::default() });
    assert_eq!(r.get_pixel(0, 39).0[..2], [0, 0]);
    let f = apply_edits(&img, &PhotoSpec { flip_h: true, ..Default::default() });
    assert_eq!(f.get_pixel(0, 0).0[..2], [39, 0]);
    let f = apply_edits(&img, &PhotoSpec { flip_v: true, ..Default::default() });
    assert_eq!(f.get_pixel(0, 0).0[..2], [0, 19]);
    // flips come first, then the turn; the crop sees the turned picture
    let c = apply_edits(&img, &PhotoSpec { turns: 1, crop: Some([0.0, 0.0, 1.0, 0.5]), ..Default::default() });
    assert_eq!(c.dimensions(), (20, 20));
}

#[test]
fn straightening_keeps_the_canvas_and_leaves_corners_transparent() {
    let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(60, 40, Rgba([200, 100, 50, 255])));
    let out = apply_edits(&img, &PhotoSpec { angle: 10.0, ..Default::default() });
    assert_eq!(out.dimensions(), (60, 40));
    assert_eq!(out.get_pixel(30, 20).0, [200, 100, 50, 255]);
    assert_eq!(out.get_pixel(0, 0).0[3], 0);
    // zero degrees is a no-op
    assert_eq!(apply_edits(&img, &PhotoSpec::default()).to_rgba8().as_raw(), img.to_rgba8().as_raw());
}

#[test]
fn resize_to_exact_size() {
    let img = test_image(100, 50);
    let out = apply_edits(&img, &PhotoSpec { crop: Some([0.0, 0.0, 0.5, 1.0]), resize: Some([20, 40]), ..Default::default() });
    assert_eq!(out.dimensions(), (20, 40));
}

fn jpeg_with_orientation(w: u32, h: u32, orientation: u8) -> Vec<u8> {
    let img = test_image(w, h);
    let jpeg = encode(&img, "jpg", Quality::default()).unwrap();
    // APP1 with a one-entry Exif IFD holding the orientation tag, inserted right after SOI.
    let mut exif: Vec<u8> = vec![0xFF, 0xE1, 0x00, 0x22];
    exif.extend_from_slice(b"Exif\0\0");
    exif.extend_from_slice(&[b'I', b'I', 0x2A, 0, 8, 0, 0, 0]);
    exif.extend_from_slice(&[1, 0]);
    exif.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, orientation, 0, 0, 0]);
    exif.extend_from_slice(&[0, 0, 0, 0]);
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&exif);
    out.extend_from_slice(&jpeg[2..]);
    out
}

#[test]
fn exif_orientation_is_applied_on_load() {
    let d = scratch("exif");
    std::fs::write(d.join("plain.jpg"), jpeg_with_orientation(40, 20, 1)).unwrap();
    std::fs::write(d.join("rot.jpg"), jpeg_with_orientation(40, 20, 6)).unwrap();
    assert_eq!(load_oriented(&d.join("plain.jpg")).unwrap().dimensions(), (40, 20));
    assert_eq!(load_oriented(&d.join("rot.jpg")).unwrap().dimensions(), (20, 40), "orientation 6 turns the picture a quarter");
}

#[test]
fn every_picture_format_encodes_and_reads_back() {
    let img = test_image(48, 32);
    for fmt in ["png", "jpg", "webp", "bmp", "tiff", "ico"] {
        let bytes = encode(&img, fmt, Quality::default()).unwrap_or_else(|e| panic!("{fmt}: {e}"));
        assert!(bytes.len() > 40, "{fmt}");
        let back = image::load_from_memory(&bytes).unwrap_or_else(|e| panic!("{fmt} does not read back: {e}"));
        if fmt != "ico" {
            assert_eq!(back.dimensions(), (48, 32), "{fmt}");
        } else {
            assert_eq!(back.width(), 48, "the largest size not above the picture");
        }
    }
    let pdf = encode(&img, "pdf", Quality::default()).unwrap();
    assert!(pdf.starts_with(b"%PDF-1.4") && pdf.ends_with(b"%%EOF\n"));
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/Width 48") && text.contains("/MediaBox [0 0 36.00 24.00]") && text.contains("/DCTDecode"));
    // xref offsets point at the objects
    let tail = String::from_utf8_lossy(&pdf[pdf.len() - 40..]).into_owned();
    let start: usize = tail.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
    assert!(pdf[start..].starts_with(b"xref"));
    assert!(encode(&img, "xyz", Quality::default()).is_err());
}

#[test]
fn transparency_is_flattened_on_white_for_jpeg_and_kept_for_png_and_webp() {
    let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(8, 8, Rgba([255, 0, 0, 0])));
    let j = image::load_from_memory(&encode(&img, "jpg", Quality::default()).unwrap()).unwrap().to_rgb8();
    assert!(j.get_pixel(4, 4).0.iter().all(|c| *c > 240));
    let png = image::load_from_memory(&encode(&img, "png", Quality::default()).unwrap()).unwrap().to_rgba8();
    assert_eq!(png.get_pixel(4, 4).0[3], 0);
}

#[test]
fn quality_changes_the_size() {
    let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(200, 200, |x, y| Rgba([(x * 7 % 256) as u8, (y * 13 % 256) as u8, ((x * y) % 256) as u8, 255])));
    let hi = encode(&img, "jpg", Quality { jpg: 95, webp: 95 }).unwrap().len();
    let lo = encode(&img, "jpg", Quality { jpg: 30, webp: 30 }).unwrap().len();
    assert!(lo < hi);
    let hi = encode(&img, "webp", Quality { jpg: 95, webp: 95 }).unwrap().len();
    let lo = encode(&img, "webp", Quality { jpg: 30, webp: 30 }).unwrap().len();
    assert!(lo < hi);
}

#[test]
fn preview_is_reduced() {
    let img = test_image(200, 100);
    let (bytes, w, h) = preview(&img, 50).unwrap();
    assert_eq!((w, h), (50, 25));
    assert_eq!(image::load_from_memory(&bytes).unwrap().dimensions(), (50, 25));
}

// ───────────── the menu trigger ─────────────

fn run(t: &mut Trigger, evs: &[Ev]) -> Vec<Act> {
    evs.iter().map(|e| t.on(*e)).filter(|a| *a != Act::None).collect()
}

fn ctrl(down: bool) -> Ev {
    Ev::Key { bit: L_CTRL, down }
}

#[test]
fn menu_appears_after_a_drag_with_ctrl_held() {
    let mut t = Trigger::new();
    let acts = run(&mut t, &[ctrl(true), Ev::Down(100, 100), Ev::Move(103, 100), Ev::Move(112, 100), Ev::Move(130, 100)]);
    assert_eq!(acts, vec![Act::Show(112, 100)], "shown once, as soon as the pointer moved more than 8 px");
}

#[test]
fn ctrl_pressed_after_the_drag_started_also_works() {
    let mut t = Trigger::new();
    let acts = run(&mut t, &[Ev::Down(0, 0), Ev::Move(50, 0), Ev::Move(60, 5), ctrl(true)]);
    assert_eq!(acts, vec![Act::Show(60, 5)]);
}

#[test]
fn no_menu_without_the_key_or_without_movement_or_without_the_button() {
    let mut t = Trigger::new();
    assert!(run(&mut t, &[Ev::Down(0, 0), Ev::Move(50, 0), Ev::Up]).is_empty());
    let mut t = Trigger::new();
    assert!(run(&mut t, &[ctrl(true), Ev::Down(0, 0), Ev::Move(5, 5), Ev::Move(0, 6), Ev::Up]).is_empty(), "a click is not a drag");
    let mut t = Trigger::new();
    assert!(run(&mut t, &[ctrl(true), Ev::Move(500, 500), Ev::Move(900, 900)]).is_empty(), "moving the pointer alone does nothing");
}

#[test]
fn release_hides_and_reports_the_position() {
    let mut t = Trigger::new();
    let acts = run(&mut t, &[ctrl(true), Ev::Down(0, 0), Ev::Move(20, 0), Ev::Move(30, 0), Ev::Up, Ev::Move(500, 0)]);
    assert_eq!(acts, vec![Act::Show(20, 0), Act::Release(30, 0)]);
    assert!(!t.shown);
}

#[test]
fn escape_hides_and_keeps_it_away_until_the_button_goes_up() {
    let mut t = Trigger::new();
    let acts = run(&mut t, &[ctrl(true), Ev::Down(0, 0), Ev::Move(20, 0), Ev::Esc, Ev::Move(40, 0), Ev::Move(60, 0)]);
    assert_eq!(acts, vec![Act::Show(20, 0), Act::Hide]);
    let acts = run(&mut t, &[Ev::Up, Ev::Down(0, 0), Ev::Move(30, 0)]);
    assert_eq!(acts, vec![Act::Show(30, 0)], "the next drag works again");
}

#[test]
fn the_menu_hides_when_the_pointer_leaves() {
    let mut t = Trigger::new();
    t.radius = 250;
    let acts = run(&mut t, &[ctrl(true), Ev::Down(0, 0), Ev::Move(20, 0), Ev::Move(200, 0), Ev::Move(260, 0), Ev::Move(271, 0), Ev::Move(20, 0)]);
    assert_eq!(acts, vec![Act::Show(20, 0), Act::Hide], "hidden once, and it does not come back in the same drag");
}

#[test]
fn tab_and_wheel_switch_the_mode_only_while_visible() {
    let mut t = Trigger::new();
    assert!(run(&mut t, &[Ev::Toggle]).is_empty());
    let acts = run(&mut t, &[ctrl(true), Ev::Down(0, 0), Ev::Move(20, 0), Ev::Toggle, Ev::Toggle]);
    assert_eq!(acts, vec![Act::Show(20, 0), Act::Mode, Act::Mode]);
}

#[test]
fn trigger_settings() {
    assert_eq!(required_groups("ctrl"), 1);
    assert_eq!(required_groups("alt"), 2);
    assert_eq!(required_groups("shift"), 4);
    assert_eq!(required_groups("ctrl+shift"), 5);
    // Alt as the trigger: Ctrl alone is not enough.
    let mut t = Trigger::new();
    t.groups = required_groups("alt");
    assert!(run(&mut t, &[ctrl(true), Ev::Down(0, 0), Ev::Move(30, 0)]).is_empty());
    assert_eq!(run(&mut t, &[Ev::Key { bit: R_ALT, down: true }]), vec![Act::Show(30, 0)]);
    // Ctrl+Shift needs both; one of two held Ctrl keys released keeps the group held.
    let mut t = Trigger::new();
    t.groups = required_groups("ctrl+shift");
    run(&mut t, &[ctrl(true), Ev::Key { bit: R_CTRL, down: true }, ctrl(false)]);
    assert!(t.held & R_CTRL != 0);
    assert!(run(&mut t, &[Ev::Down(0, 0), Ev::Move(30, 0)]).is_empty());
    assert_eq!(run(&mut t, &[Ev::Key { bit: L_SHIFT, down: true }]), vec![Act::Show(30, 0)]);
}

#[test]
fn variable_frame_rate_is_read_from_the_frame_times() {
    let cfr = parse_packets(&(0..30).map(|i| format!("{:.6},K_", i as f64 * 1001.0 / 30000.0)).collect::<Vec<_>>().join("\n"));
    assert!(!cfr.is_variable());
    let vfr = parse_packets("0.0,K_\n0.044,__\n0.078,__\n0.100,__\n0.121,__\n0.151,__\n0.190,__");
    assert!(vfr.is_variable());
    assert!(!parse_packets("0.0,K_\n0.5,K_").is_variable());
}

#[test]
fn containers_without_an_index_are_read_early_and_cut_by_decoding() {
    let mut pr = probe_h264_aac();
    pr.format_name = "mpegts".into();
    pr.duration = 600.0;
    let spec = MediaSpec { format: "mp4".into(), cut_in: Some(100.0), cut_out: Some(110.0), ..Default::default() };
    let a = &plan(&spec, &pr, true).steps[0].args;
    // input seek 20 s early, output seek 19.999 s into the decoded stream, output length 10 s
    assert_eq!(a[idx(a, "-ss") + 1], "80");
    let second = a.iter().rposition(|x| x == "-ss").unwrap();
    assert!(second > idx(a, "-i") && a[second + 1] == "19.999" && a[idx(a, "-t") + 1] == "10");
    // near the start there is nothing to read early
    let a = &plan(&MediaSpec { cut_in: Some(5.0), ..spec.clone() }, &pr, true).steps[0].args;
    assert_eq!(a.iter().filter(|x| *x == "-ss").count(), 1);
    assert!(idx(a, "-ss") > idx(a, "-i") && a[idx(a, "-ss") + 1] == "4.999");
    // stream copy is not offered there: the cut is exact
    let a = &plan(&MediaSpec { fast: true, keyframe: Some(90.0), ..spec.clone() }, &pr, true).steps[0].args;
    assert!(has(a, &["-c:v", "libx264"]));
    assert!(!fast_cut_available(&pr));
    pr.format_name = "matroska,webm".into();
    assert!(fast_cut_available(&pr));
}

#[test]
fn newer_release_tags() {
    use formora_lib::config::is_newer;
    assert!(is_newer("v1.0.1", "1.0.0") && is_newer("v1.1.0", "1.0.9") && is_newer("2.0", "1.9.9"));
    assert!(!is_newer("v1.0.0", "1.0.0") && !is_newer("v0.9.9", "1.0.0") && !is_newer("v1.0.0-rc1", "1.0.0"));
}

#[test]
fn extracted_audio_goes_into_the_native_container_of_its_codec() {
    for (codec, ext) in [("aac", "m4a"), ("alac", "m4a"), ("mp3", "mp3"), ("opus", "opus"), ("vorbis", "ogg"), ("flac", "flac"), ("pcm_s16le", "wav"), ("pcm_s24le", "wav"), ("pcm_s16be", "mka"), ("ac3", "mka"), ("eac3", "mka"), ("dts", "mka"), ("wmav2", "mka"), ("", "mka")] {
        assert_eq!(extract_ext(codec), ext, "{codec}");
    }
    // "audio" is offered for video only, never for audio files or a mix.
    assert!(targets_for(&[p("a.mp4")]).contains(&"audio"));
    assert!(!targets_for(&[p("a.mp3")]).contains(&"audio"));
    assert!(!targets_for(&[p("a.mp4"), p("b.mp3")]).contains(&"audio"));
    // The copy is used whenever the codec fits the container.
    let mut pr = probe_h264_aac();
    for (codec, ext) in [("aac", "m4a"), ("mp3", "mp3"), ("opus", "opus"), ("vorbis", "ogg"), ("flac", "flac"), ("pcm_s16le", "wav"), ("ac3", "mka")] {
        pr.audio.as_mut().unwrap().codec = codec.into();
        let a = &plan(&MediaSpec { format: ext.into(), ..Default::default() }, &pr, true).steps[0].args;
        assert!(has(a, &["-c:a", "copy"]), "{codec} -> {ext} is copied: {a:?}");
        assert!(a.contains(&"-vn".to_string()), "{codec}");
    }
}

// ───────────────────────────── the native ring ─────────────────────────────

use formora_lib::menu::{self, Mode};
use formora_lib::ring;

fn lists_of(files: &[&str]) -> menu::Lists {
    menu::lists_for(&files.iter().map(|f| PathBuf::from(f)).collect::<Vec<_>>())
}

#[test]
fn ring_hit_testing_follows_the_segments() {
    let l = lists_of(&["a.png"]);
    let segs = menu::segments(&l, Mode::Convert, "en");
    assert_eq!(segs.len(), 7);
    // Centre, then the first segment is just right of 12 o'clock, the gap between ring and centre hits nothing.
    assert_eq!(ring::hit(&segs, 0.0, 0.0).as_deref(), Some("center"));
    assert_eq!(ring::hit(&segs, 5.0, -120.0).as_deref(), Some("jpg"));
    assert_eq!(ring::hit(&segs, -5.0, -120.0).as_deref(), Some("pdf"));
    assert_eq!(ring::hit(&segs, 120.0, 5.0).as_deref(), Some("webp"));
    assert_eq!(ring::hit(&segs, 0.0, -300.0), None);
    assert_eq!(ring::hit(&segs, 0.0, -68.0), None);
    // A video has more than eight targets: the rest sit on a second ring.
    // Up to ten segments fit on the inner ring; a video has nine.
    let v = menu::segments(&lists_of(&["a.mkv"]), Mode::Convert, "en");
    assert_eq!(v.len(), 9);
    assert!(ring::place(&v).iter().all(|p| !p.second_ring));
    // The eleventh starts the outer ring: as wide as the inner ones, centred at the bottom.
    let many: Vec<ring::Seg> = (0..12).map(|i| ring::Seg { id: format!("s{i}"), label: format!("S{i}"), icon: None }).collect();
    let placed = ring::place(&many);
    let outer: Vec<_> = placed.iter().filter(|p| p.second_ring).collect();
    assert_eq!(outer.len(), 2);
    assert!((outer[0].a1 - outer[0].a0 - std::f32::consts::TAU / 10.0).abs() < 1e-4);
    assert!(((outer[0].a0 + outer[1].a1) / 2.0 - std::f32::consts::PI).abs() < 1e-4);
    assert_eq!(ring::hit(&many, 0.0, 200.0).is_some(), true, "bottom of the outer ring is hit");
    assert_eq!(ring::hit(&many, 0.0, -200.0), None, "top of the outer ring is empty");
}

#[test]
fn ring_texts_per_language_and_mode() {
    let v = lists_of(&["a.mp4"]);
    let segs = menu::segments(&v, Mode::Convert, "ru");
    let audio = segs.iter().find(|s| s.id == "audio").unwrap();
    assert_eq!(audio.label, "Извлечь звук");
    assert_eq!(audio.icon, Some("audio"));
    assert_eq!(menu::caption(&v, Mode::Convert, Some("audio"), "en"), "Drop to extract the sound");
    // Nothing known about the files yet: the ring waits for them.
    assert_eq!(menu::caption(&menu::Lists::default(), Mode::Convert, None, "en"), "Drag files here");
    assert_eq!(menu::caption(&lists_of(&["a.png"]), Mode::Convert, Some("webp"), "en"), "Drop to convert to WEBP");
    // A single audio file can be converted or trimmed; the ring starts with Convert.
    assert_eq!(menu::start_mode(&lists_of(&["a.mp3"])), Mode::Convert);
    // The centre stays inside the picture near an edge.
    let (cx, cy) = menu::clamp_center((10.0, 10.0), 11);
    assert!(cx >= 236.0 && cy >= 236.0);
}

fn shots_dir() -> PathBuf {
    std::env::var("FORMORA_SHOTS").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir().join("formora-ring-shots"))
}

#[test]
fn ring_renders_every_mode_and_theme() {
    let dir = shots_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let mut r = ring::Renderer::new();
    let cases: &[(&str, &[&str], Mode, Option<&str>, &str)] = &[
        ("photo-convert", &["a.png"], Mode::Convert, Some("webp"), "en"),
        ("photo-edit", &["a.png"], Mode::Edit, Some("resize"), "en"),
        ("video-convert", &["a.mp4"], Mode::Convert, Some("audio"), "en"),
        ("video-edit", &["a.mp4"], Mode::Edit, None, "ru"),
        ("video-convert-uk", &["a.mp4"], Mode::Convert, None, "uk"),
        ("waiting", &[], Mode::Convert, None, "en"),
    ];
    for dark in [false, true] {
        for (name, files, mode, active, lang) in cases {
            let l = lists_of(files);
            let (cx, cy) = menu::clamp_center((280.0, 330.0), menu::segments(&l, *mode, lang).len());
            let scene = menu::scene(&l, *mode, *active, lang, dark, cx, cy);
            let pm = r.render(&scene, 1.0, 1.0);
            assert!(pm.data().chunks_exact(4).all(|p| p[3] >= 1), "no fully transparent pixel, so that every pixel catches a drop");
            // The centre is painted, the corner holds only the near-invisible floor.
            let mid = pm.pixel(cx as u32, (cy + 40.0) as u32).unwrap();
            assert!(mid.alpha() == 255, "{name}: centre is opaque");
            assert!(pm.pixel(2, 2).unwrap().alpha() <= 2, "{name}: corner is empty");
            pm.save_png(dir.join(format!("ring-{}-{name}.png", if dark { "dark" } else { "light" }))).unwrap();
        }
    }
    // 150 %: a larger bitmap with the same layout.
    let l = lists_of(&["a.mp4"]);
    let (cx, cy) = menu::clamp_center((280.0, 330.0), 10);
    let pm = r.render(&menu::scene(&l, Mode::Convert, Some("mp4"), "en", false, cx, cy), 1.5, 1.0);
    assert_eq!((pm.width(), pm.height()), (840, 930));
    pm.save_png(dir.join("ring-light-video-150.png")).unwrap();
}

#[test]
fn an_old_static_ffmpeg_copy_of_ours_is_removed_but_the_new_one_and_foreign_ones_stay() {
    let data = scratch("old-ffmpeg");
    // Nothing there: nothing to do.
    assert!(!drop_outdated_own_copy(&data));
    let own = data.join("ffmpeg");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("ffmpeg.exe"), b"old").unwrap();
    assert!(drop_outdated_own_copy(&data), "a copy without the install mark is the old static build");
    assert!(!own.exists());
    // The current build carries its mark and is kept.
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("ffmpeg.exe"), b"new").unwrap();
    std::fs::write(own.join(INSTALL_MARK), install_mark()).unwrap();
    assert!(!drop_outdated_own_copy(&data));
    assert!(own.join("ffmpeg.exe").exists());
    // A copy of somebody else (another folder) is never touched.
    let foreign = data.join("elsewhere");
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::write(foreign.join("ffmpeg.exe"), b"x").unwrap();
    drop_outdated_own_copy(&data);
    assert!(foreign.join("ffmpeg.exe").exists());
}
