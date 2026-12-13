# Formora

A small background utility to convert files and edit photos and videos quickly, part of the NIMVORO utility suite.
Hold **Ctrl** while you drag files, and a ring of target formats appears at the cursor. Drop the files on a format and a converted copy is written next to the original. Switch the ring to **Edit** to crop, resize, compress, trim to the exact frame or turn a clip into a GIF.

Tauri 2: Rust shell, TypeScript front end (no UI framework). Windows and Linux.

## Platforms

- **Windows 10/11 x64.** Needs the WebView2 runtime (preinstalled on Windows 11) for the windows; the ring itself does not use it. The Ctrl-drag ring works over Explorer, the desktop and other programs.
- **Linux x86_64**, X11 or Wayland. Needs `libwebkit2gtk-4.1` and GTK 3. **There is no Ctrl-drag menu on Linux**: a global drag hook is not possible there. Open the panel from the tray icon, drop files on it (or choose them) and click a format or an edit.

## How it works

1. Start dragging one or more files and hold the menu key (Ctrl by default; Alt, Shift or Ctrl+Shift can be chosen in Settings).
2. The ring appears at the cursor. Move onto a format and release: the files are converted, one copy per file, in the same folder (`name.ext`, `name (1).ext`, and so on; nothing is ever overwritten).
3. To edit instead, press **Tab**, turn the **mouse wheel**, or rest the pointer on the centre of the ring for a moment. The ring then offers the edits for these files. Releasing on one opens the editor.
4. Move away from the ring, press Esc or let go outside it to cancel.

A small window in the corner shows long jobs with a percentage and a Cancel button; short jobs just finish with a notification that can show the file in its folder.

| Files | Convert to | Edit |
|---|---|---|
| Pictures (JPG, PNG, WEBP, AVIF, HEIC, BMP, TIFF, GIF, ICO) | JPG, PNG, WEBP, AVIF, BMP, TIFF, ICO, PDF | Crop and rotate, Resize, Compress (several files: Resize and Compress) |
| Video (MP4, MKV, MOV, WEBM, AVI, and more) | MP4, WEBM, MOV, MKV, GIF, Extract audio, and audio only: MP3, M4A, WAV, FLAC | Trim, Crop, Compress, To GIF |
| Audio (MP3, M4A, WAV, FLAC, OGG, OPUS) | MP3, WAV, FLAC, OGG, OPUS, M4A | Trim |

**Extract audio** copies the first audio track without re-encoding into the container of its codec: AAC and ALAC to `.m4a`, MP3 to `.mp3`, Opus to `.opus`, Vorbis to `.ogg`, FLAC to `.flac`, PCM to `.wav`; AC-3, E-AC-3, DTS and anything else to `.mka`. A video without sound gets a notification and no file.

The formats offered are the ones that make sense for the dropped files (no point converting to what a file already is).

## Editors

- **Photo.** Crop with a draggable frame, a thirds grid and aspect presets, exact pixel fields, rotate by 90 degrees, flip, straighten by up to 45 degrees, resize with locked proportions or by percent, choose the format and quality. The size of the result is computed by really encoding it, so the number shown is the number you get. Undo and redo, Enter saves, Esc closes (asking first if there are unsaved changes). Edits are applied to the full-resolution original; the page only shows a preview.
- **Video and audio.** A player with a timeline, thumbnails and a waveform, In and Out handles, exact time fields (`HH:MM:SS.mmm`) and frame stepping. Keys: Space play or pause, ← → one frame, Shift+← → one second, J K L, I and O set In and Out, Home and End.
  - **Exact cut** (default): the clip contains exactly the frames between In and Out. This is checked in the tests with real encodes for 30, 29.97 and 60 fps, variable frame rate and files that do not start at zero, by comparing the frame count and the first and last frame pixel for pixel.
  - **Fast cut**: no re-encoding (stream copy), much quicker, but it can only start on a key frame. The editor shows where the clip will actually start. It is offered only for containers that can be cut reliably.
  - Crop, mute, largest height (1080, 720, 480), H.264 quality, and GIF (frame rate and width, with a proper palette).
  - Files the built-in player cannot show (HEVC, AV1 in the wrong container, AVI, and so on) get a small preview copy made in the background; saving always uses the original.
- Save writes `name_edit.ext` next to the original (never over it). **Save as** lets you choose the place and name.

## Video and audio need FFmpeg

Pictures are handled by the program itself. Video and audio use **FFmpeg** (6 or newer). Formora does not contain it. In order:

1. the path set in Settings, then
2. `ffmpeg` and `ffprobe` found in `PATH`, then
3. a copy Formora downloaded into its own data folder.

When FFmpeg is missing and you convert a video, Formora asks first and then downloads the pinned GPL build `autobuild-2026-12-12-12-49` from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds) (the shared build: about 93 MB to download and 175 MB on disk on Windows, 55 MB on Linux; an older full copy from Formora 1.0.0 is removed and offered again when needed), verifies its SHA-256 and unpacks it. Nothing is downloaded without asking. On Linux you can also install it with `sudo apt install ffmpeg`.

FFmpeg is free software under the GPL v2 or later for this build ([licence information](https://ffmpeg.org/legal.html), [source](https://ffmpeg.org/)). Formora starts it as a separate program and does not link to it. Details are in `third_party/FFMPEG.md`.

## Command line

```
formora --convert <format> <files...>   convert and exit, for example: formora --convert webp photo.png
formora --edit <file> [--tool <name>]   open the editor (crop, resize, compress, trim, gif)
formora --panel                         open the panel
formora --settings                      open the settings
```

If Formora is already running, the arguments are handed to the running instance.

## Settings

Language (English, Russian, Ukrainian), theme (system, light, dark), start with the system (on by default), the menu key, programs to ignore, whether to show the ring over full-screen programs (off by default, so games are left alone), conversion quality (JPG, WEBP, MP3, H.264), the number of files processed at once (1 to 4), FFmpeg path and download, update check, and the support block.

## Languages

The interface is available in English (default), Russian and Ukrainian. The starting language is taken from the app config (`language`), then from the `.nimvoro.json` marker next to the exe (written by the NIMVORO launcher), and falls back to English.

## Resource use

Formora is meant to sit in the tray all day. The main process holds the mouse and keyboard hooks, the tray icon, the job queue and the ring window, and nothing else. While no drag is in progress the hook callbacks only update a few integers and exit. Measured on Windows 11 (release build): main process about 1.4 MB working set at rest (7 MB while the ring is shown), 0 ms CPU over 10 s, no `msedgewebview2` process.

The ring is a native window drawn by the program itself (a layered window with per-pixel alpha, painted with tiny-skia, Lucide icons rasterised with resvg), not a web page. It is created once at start and hidden; its bitmaps exist only while it is shown. The ring is painted about 25 ms after the trigger.

Windows (editor, panel, settings, progress) are created when needed and destroyed when closed; 10 s after the last one closed no `msedgewebview2` process is left.

## Safety

- The original file is never modified or overwritten.
- Results are written to `name.ext.part` and renamed on completion; a failed or cancelled job removes the partial file.
- A drop is a copy: the menu only ever accepts the "copy" effect, so dropping on it cannot move or delete a file.
- Nothing is sent anywhere. The only network use is the optional update check and the FFmpeg download you approve.

## Build

```
npm ci
npm test                   # translation checks
npx tauri build --no-bundle
cargo test --manifest-path src-tauri/Cargo.toml   # needs ffmpeg 6+ on PATH for the media tests, which skip otherwise
```

`npm run tauri dev` runs it with live reload. A test build with the extra `--debug-show-menu <files>` command (shows the ring without dragging) can be made with `--features debug-menu`; releases never include it.

## Support

If you find Formora useful, you can support the author: <https://donatello.to/MicsGame>

![QR code](assets/support-qr.png)

## Licence

MIT, see `LICENSE`. Icons are from [Lucide](https://lucide.dev) (ISC, `third_party/LUCIDE-LICENSE.txt`). FFmpeg is a separate program under its own licence, see above.
