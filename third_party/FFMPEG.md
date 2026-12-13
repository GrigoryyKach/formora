# FFmpeg

Formora does not contain FFmpeg. Video and audio are processed by the `ffmpeg` and `ffprobe` programs, which Formora

1. uses from the path set in Settings, or
2. finds in `PATH` (version 6 or newer), or
3. downloads on request into its own data folder.

The download is the GPL build `autobuild-2026-12-12-12-49` of **BtbN/FFmpeg-Builds**
(<https://github.com/BtbN/FFmpeg-Builds>), in its "shared" flavour (`ffmpeg` and `ffprobe` use common libraries; only `bin/` and the licence are unpacked), checked against a SHA-256 hash pinned in the source
(`src-tauri/src/ffmpeg.rs`). FFmpeg is licensed under the GPL v2 or later for this build
(<https://ffmpeg.org/legal.html>); its source code is available from <https://ffmpeg.org/> and from the BtbN project.
Formora runs it as a separate program and does not link against it.
