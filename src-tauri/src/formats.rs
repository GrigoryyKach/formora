//! File kinds, the conversion targets offered for a set of files, and output file names.

use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Video,
    Audio,
}

pub const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "ico", "avif", "heic", "heif"];
pub const VIDEO_EXT: &[&str] = &["mp4", "mov", "mkv", "webm", "avi", "wmv", "flv", "m4v", "ts"];
pub const AUDIO_EXT: &[&str] = &["mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "wma", "mka"];

/// Target format ids in the order the menu shows them.
pub const IMAGE_TARGETS: &[&str] = &["png", "jpg", "webp", "bmp", "tiff", "ico", "avif", "pdf"];
pub const VIDEO_TARGETS: &[&str] = &["mp4", "webm", "mkv", "mov", "gif", "audio", "mp3", "m4a", "wav", "flac"];
pub const AUDIO_TARGETS: &[&str] = &["mp3", "wav", "flac", "ogg", "opus", "m4a"];

/// Lower-case extension without the dot, with spelling variants folded together (`jpeg` -> `jpg`, `tif` -> `tiff`).
pub fn canon_ext(path: &Path) -> String {
    let e = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match e.as_str() {
        "jpeg" => "jpg".into(),
        "tif" => "tiff".into(),
        "heif" => "heic".into(),
        _ => e,
    }
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    let e = path.extension()?.to_string_lossy().to_lowercase();
    let e = e.as_str();
    if IMAGE_EXT.contains(&e) {
        Some(Kind::Image)
    } else if VIDEO_EXT.contains(&e) {
        Some(Kind::Video)
    } else if AUDIO_EXT.contains(&e) {
        Some(Kind::Audio)
    } else {
        None
    }
}

fn targets_of(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Image => IMAGE_TARGETS,
        Kind::Video => VIDEO_TARGETS,
        Kind::Audio => AUDIO_TARGETS,
    }
}

/// What the menu shows for a drop of `files`: the kind when all files share one, and the conversion targets.
/// For files of different kinds only the targets every file can produce remain (video + audio -> audio formats).
/// A target that every file already has is left out. Files Formora cannot read give an empty list.
pub fn targets_for(files: &[PathBuf]) -> Vec<&'static str> {
    if files.is_empty() {
        return Vec::new();
    }
    let mut kinds = Vec::with_capacity(files.len());
    for f in files {
        match kind_of(f) {
            Some(k) => kinds.push(k),
            None => return Vec::new(),
        }
    }
    let mut out: Vec<&'static str> = targets_of(kinds[0]).to_vec();
    for k in &kinds[1..] {
        let t = targets_of(*k);
        out.retain(|id| t.contains(id));
    }
    let first = canon_ext(&files[0]);
    if files.iter().all(|f| canon_ext(f) == first) {
        out.retain(|id| *id != first);
    }
    out
}

/// The single kind of a set of files, or `None` when they are mixed or unreadable.
pub fn common_kind(files: &[PathBuf]) -> Option<Kind> {
    let first = kind_of(files.first()?)?;
    files.iter().all(|f| kind_of(f) == Some(first)).then_some(first)
}

/// Edit actions for a set of files: one file gets the full set, several files of one kind only the batch ones.
pub fn edits_for(files: &[PathBuf]) -> Vec<&'static str> {
    let Some(kind) = common_kind(files) else { return Vec::new() };
    let single = files.len() == 1;
    match (kind, single) {
        (Kind::Image, true) => vec!["crop", "resize", "compress"],
        (Kind::Image, false) => vec!["resize", "compress"],
        (Kind::Video, true) => vec!["trim", "crop", "compress", "gif"],
        (Kind::Video, false) => vec!["compress"],
        (Kind::Audio, true) => vec!["trim"],
        (Kind::Audio, false) => Vec::new(),
    }
}

/// Extension a target id is written with.
pub fn target_ext(id: &str) -> &str {
    id
}

/// `dir/stem.ext`, or `dir/stem (1).ext`, `(2)`... when the name is taken on disk or already reserved by another job.
pub fn unique_path(dir: &Path, stem: &str, ext: &str, reserved: &HashSet<PathBuf>) -> PathBuf {
    let taken = |p: &PathBuf| p.exists() || reserved.contains(p) || part_path(p).exists();
    let first = dir.join(format!("{stem}.{ext}"));
    if !taken(&first) {
        return first;
    }
    let mut n = 1u32;
    loop {
        let p = dir.join(format!("{stem} ({n}).{ext}"));
        if !taken(&p) {
            return p;
        }
        n += 1;
    }
}

/// Where a result is written before it is renamed to its final name.
pub fn part_path(out: &Path) -> PathBuf {
    let mut s = out.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

/// Output of a conversion: next to the source, same stem, new extension.
pub fn convert_output(src: &Path, ext: &str, reserved: &HashSet<PathBuf>) -> PathBuf {
    let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    unique_path(&dir, &stem, ext, reserved)
}

/// Output of "Save" in an editor: `stem_edit.ext` next to the source (numbered when taken).
pub fn edit_output(src: &Path, ext: &str, reserved: &HashSet<PathBuf>) -> PathBuf {
    let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    unique_path(&dir, &format!("{stem}_edit"), ext, reserved)
}
