pub mod config;
pub mod ffmpeg;
pub mod formats;
#[cfg(windows)]
pub mod hook_win;
pub mod imaging;
pub mod selfupdate;
pub mod trigger;

pub fn run() {}
