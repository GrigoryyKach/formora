//! Settings file and data folder.
//!
//! `config.json` lives in the data folder (`%APPDATA%\Formora`, `~/.config/Formora`).
//! `FORMORA_DATA_DIR` overrides the folder; in that mode nothing outside it is touched
//! (no autostart entry, no toast registration), which is what the tests and demo runs use.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    /// `en`, `ru` or `uk`; absent until the first start decides (marker next to the exe, then `en`).
    pub language: Option<String>,
    /// `system`, `light` or `dark`.
    pub theme: String,
    pub autostart: bool,
    /// `ctrl`, `alt`, `shift` or `ctrl+shift`.
    pub trigger: String,
    /// Executable names (`photoshop.exe`) in front of which the menu never appears.
    pub excluded: Vec<String>,
    pub over_fullscreen: bool,
    pub jpg_quality: u8,
    pub webp_quality: u8,
    pub mp3_kbps: u32,
    pub h264_crf: u8,
    pub concurrency: u8,
    pub ffmpeg_path: String,
    pub check_updates: bool,
    /// Keep one hidden menu window ready (faster, but a WebView2 process stays alive).
    pub menu_prewarm: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: None,
            theme: "system".into(),
            autostart: true,
            trigger: "ctrl".into(),
            excluded: Vec::new(),
            over_fullscreen: false,
            jpg_quality: 90,
            webp_quality: 85,
            mp3_kbps: 192,
            h264_crf: 20,
            concurrency: 2,
            ffmpeg_path: String::new(),
            check_updates: true,
            // Measured: a menu window built on demand takes about 0.5 s to appear, a kept-ready one about 40 ms.
            menu_prewarm: true,
        }
    }
}

impl Config {
    /// Brings every value into its allowed range (the file may be edited by hand).
    pub fn sanitize(&mut self) {
        if !matches!(self.theme.as_str(), "system" | "light" | "dark") {
            self.theme = "system".into();
        }
        if !matches!(self.trigger.as_str(), "ctrl" | "alt" | "shift" | "ctrl+shift") {
            self.trigger = "ctrl".into();
        }
        if let Some(l) = &self.language {
            if !matches!(l.as_str(), "en" | "ru" | "uk") {
                self.language = None;
            }
        }
        self.jpg_quality = self.jpg_quality.clamp(1, 100);
        self.webp_quality = self.webp_quality.clamp(1, 100);
        self.mp3_kbps = self.mp3_kbps.clamp(64, 320);
        self.h264_crf = self.h264_crf.clamp(10, 40);
        self.concurrency = self.concurrency.clamp(1, 4);
        self.excluded = self.excluded.iter().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
    }

    pub fn parse(text: &str) -> Config {
        let mut c: Config = serde_json::from_str(text).unwrap_or_default();
        c.sanitize();
        c
    }
}

/// True when `FORMORA_DATA_DIR` is set: a test or demo run that must not touch the registry or the real config.
pub fn sandboxed() -> bool {
    std::env::var_os("FORMORA_DATA_DIR").is_some()
}

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("FORMORA_DATA_DIR") {
        return PathBuf::from(d);
    }
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("Formora")
}

/// Reads a text file, dropping a UTF-8 byte-order mark if there is one.
pub fn read_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Some(text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text))
}

/// Writes through a temporary file and renames it over the target, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

pub fn config_file() -> PathBuf {
    data_dir().join("config.json")
}

pub fn load() -> Config {
    read_text(&config_file()).map(|t| Config::parse(&t)).unwrap_or_default()
}

pub fn save(c: &Config) -> std::io::Result<()> {
    write_atomic(&config_file(), &serde_json::to_string_pretty(c).unwrap_or_default())
}

/// `language` from the `.nimvoro.json` marker the launcher writes next to the exe.
pub fn marker_language(exe_dir: &Path) -> Option<String> {
    let text = read_text(&exe_dir.join(".nimvoro.json"))?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let lang = v.get("language")?.as_str()?;
    matches!(lang, "en" | "ru" | "uk").then(|| lang.to_string())
}

/// `owner/name` with the characters GitHub allows.
pub fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let (Some(a), Some(b), None) = (parts.next(), parts.next(), parts.next()) else { return false };
    let ok = |s: &str| !s.is_empty() && s != "." && s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    ok(a) && ok(b)
}

/// `true` if `candidate` is a newer release than `current` (semver without pre-release; a leading `v` is ignored).
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (parse(candidate), parse(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}
