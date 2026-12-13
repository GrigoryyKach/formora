// Bridge to the Rust side. Every window loads this; it only forwards calls.
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export type Lang = 'en' | 'ru' | 'uk';
export type Kind = 'image' | 'video' | 'audio';

export interface Config {
  language: Lang | null;
  theme: 'system' | 'light' | 'dark';
  autostart: boolean;
  trigger: 'ctrl' | 'alt' | 'shift' | 'ctrl+shift';
  excluded: string[];
  overFullscreen: boolean;
  jpgQuality: number;
  webpQuality: number;
  mp3Kbps: number;
  h264Crf: number;
  concurrency: number;
  ffmpegPath: string;
  checkUpdates: boolean;
  menuPrewarm: boolean;
}

export interface FfmpegStatus {
  found: boolean;
  version: string;
  path: string;
  downloadMb: number;
}

export interface InitData {
  config: Config;
  language: Lang;
  version: string;
  dataDir: string;
  platform: 'windows' | 'linux';
  sandboxed: boolean;
  ffmpeg: FfmpegStatus;
  autostartActual: boolean;
  update: string | null;
  repo: string;
  supportUrl: string;
  buildTag: string;
}

export interface FileInfo {
  path: string;
  name: string;
  kind: Kind | null;
}

export interface Lists {
  files: FileInfo[];
  kind: Kind | null;
  targets: string[];
  edits: string[];
}

export interface MenuInit {
  lang: Lang;
  theme: string;
  cx: number;
  cy: number;
  scale: number;
  lists: Lists;
  shownMs: number | null;
}

export interface JobView {
  id: number;
  batch: number;
  name: string;
  label: string;
  state: 'queued' | 'running' | 'done' | 'failed' | 'cancelled';
  percent: number;
  out: string | null;
  error: string | null;
  details: string | null;
}

export interface Download {
  phase: 'idle' | 'downloading' | 'verifying' | 'extracting' | 'done' | 'failed';
  done: number;
  total: number;
  error: string | null;
}

export interface PhotoInfo {
  width: number;
  height: number;
  name: string;
  path: string;
  ext: string;
  size: number;
  hasAlpha: boolean;
}

export interface PhotoSpec {
  flipH: boolean;
  flipV: boolean;
  turns: number;
  angle: number;
  crop: [number, number, number, number] | null;
  resize: [number, number] | null;
  scalePct?: number | null;
  format: string;
  quality: number | null;
}

export interface Probe {
  duration: number;
  startTime: number;
  formatName: string;
  video: { codec: string; pixFmt: string; width: number; height: number; rotation: number; fps: number; avgFps: number; vfr: boolean; start: number; nbFrames: number | null } | null;
  audio: { codec: string; sampleRate: number; channels: number } | null;
}

export interface MediaInfo {
  probe: Probe;
  name: string;
  path: string;
  size: number;
  frames: number[];
  keys: number[];
  variable: boolean;
  playable: boolean;
  fastOk: boolean;
}

export interface MediaSpec {
  format: string;
  cutIn: number | null;
  cutOut: number | null;
  fast: boolean;
  keyframe: number | null;
  crop: [number, number, number, number] | null;
  mute: boolean;
  maxHeight: number | null;
  crf: number | null;
  mp3Kbps: number | null;
  gifFps: number | null;
  gifWidth: number | null;
}

export interface SessionInfo {
  files: FileInfo[];
  tool: string;
  kind: Kind | null;
}

export interface UpdatePhase {
  phase: 'idle' | 'downloading' | 'verifying' | 'installing' | 'restarting' | 'failed';
  done: number;
  total: number;
  error: string | null;
}

export const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export const api = {
  init: () => invoke<InitData>('init_state'),
  saveConfig: (config: Config) => invoke<Config>('save_config', { config }),
  menuReady: () => invoke<MenuInit>('menu_ready'),
  menuClose: () => invoke<void>('menu_close'),
  menuPainted: () => invoke<void>('menu_painted'),
  lists: (files: string[]) => invoke<Lists>('lists', { files }),
  runAction: (kind: 'convert' | 'edit', id: string, files: string[]) => invoke<void>('run_action', { kind, id, files }),
  pickFiles: () => invoke<string[]>('pick_files'),
  pickSave: (name: string, ext: string) => invoke<string | null>('pick_save', { name, ext }),
  pickFfmpeg: () => invoke<string | null>('pick_ffmpeg'),
  queue: () => invoke<JobView[]>('queue_snapshot'),
  cancelJob: (id: number) => invoke<void>('cancel_job', { id }),
  reveal: (path: string) => invoke<void>('reveal', { path }),
  ffmpegInfo: () => invoke<FfmpegStatus>('ffmpeg_info'),
  ffmpegCheck: (path: string | null) => invoke<FfmpegStatus>('ffmpeg_check', { path }),
  ffmpegDownload: () => invoke<void>('ffmpeg_download'),
  ffmpegDownloadState: () => invoke<Download>('ffmpeg_download_state'),
  closeWindow: (label: string) => invoke<void>('close_window', { label }),
  openSettings: () => invoke<void>('open_settings'),
  exit: () => invoke<void>('exit_app'),
  editorInit: (label: string) => invoke<SessionInfo>('editor_init', { label }),
  photoOpen: (label: string) => invoke<PhotoInfo>('photo_open', { label }),
  photoPreview: async (label: string, maxSide: number) => new Uint8Array(await invoke<ArrayBuffer>('photo_preview', { label, maxSide })),
  photoEstimate: (label: string, spec: PhotoSpec) => invoke<number>('photo_estimate', { label, spec }),
  photoSave: (label: string, spec: PhotoSpec, dest: string | null) => invoke<string>('photo_save', { label, spec, dest }),
  mediaOpen: (label: string) => invoke<MediaInfo>('media_open', { label }),
  mediaProxy: (label: string) => invoke<void>('media_proxy', { label }),
  mediaThumbs: (label: string, count: number) => invoke<void>('media_thumbs', { label, count }),
  mediaWave: (label: string) => invoke<void>('media_wave', { label }),
  mediaSave: (label: string, spec: MediaSpec, dest: string | null) => invoke<string>('media_save', { label, spec, dest }),
  batchRun: (files: string[], params: { op: string; percent?: number; quality?: number; maxHeight?: number | null; crf?: number }) => invoke<number>('batch_run', { files, params }),
  checkUpdate: () => invoke<{ tag: string; url: string } | null>('check_update'),
  applyUpdate: () => invoke<'launcher' | 'self' | 'page'>('apply_update'),
  updatePhase: () => invoke<UpdatePhase>('update_phase'),
  openUrl: (url: string) => invoke<void>('open_url', { url }),
};

export function on<T>(event: string, fn: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(event, (e) => fn(e.payload));
}

/** `true` if `candidate` is newer than `current` (semver without pre-release). */
export function isNewer(candidate: string, current: string): boolean {
  const parse = (v: string) => v.trim().replace(/^[vV]/, '').split(/[-+]/)[0].split('.').map((p) => parseInt(p, 10) || 0);
  const a = parse(candidate);
  const b = parse(current);
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    const x = a[i] ?? 0;
    const y = b[i] ?? 0;
    if (x !== y) return x > y;
  }
  return false;
}
