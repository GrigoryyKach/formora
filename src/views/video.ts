// Video and audio editor: frame-exact trim, crop, compress, to GIF.
//
// Time in this page is "UI time": presentation time minus the file's start time, so the first frame is 00:00:00.000
// whatever the container says. Rust sends frame times and key frames already shifted. In is the start of a frame and
// Out is the end of the last kept frame (the start of the next one), so the kept part is whole frames.
import { convertFileSrc } from '@tauri-apps/api/core';
import { api, on, type MediaInfo, type MediaSpec } from '../api';
import { boot, clamp, confirmDialog, fmtBytes, fmtTime, init, parseTime, seg, slider, titlebar, toast, winLabel } from '../common';
import { h, svg } from '../dom';
import { icons } from '../icons';
import { t } from '../i18n';

type Tool = 'trim' | 'crop' | 'compress' | 'gif';

const VIDEO_FORMATS = ['mp4', 'webm', 'mov', 'mkv', 'gif', 'mp3'];
const AUDIO_FORMATS = ['mp3', 'm4a', 'wav', 'flac', 'ogg'];

export async function mountVideo(tool: string, audioOnly: boolean): Promise<void> {
  await boot(false);
  const label = winLabel();
  const root = document.getElementById('app')!;
  document.title = 'Formora';

  let info: MediaInfo;
  try {
    info = await api.mediaOpen(label);
  } catch (e) {
    root.append(titlebar({ title: 'Formora' }), h('div', { class: 'dlg-body' }, h('p', { class: 'bad' }, String(e)), h('button', { class: 'btn', onclick: () => void api.closeWindow(label) }, t('dlg.cancel'))));
    return;
  }
  const v = info.probe.video;
  const isAudio = !v || audioOnly;
  const frames = info.frames;
  const dur = Math.max(0.001, info.probe.duration);
  const fps = v ? v.avgFps || v.fps || 30 : 0;
  const lastDur = frames.length > 1 ? frames[frames.length - 1] - frames[frames.length - 2] : fps ? 1 / fps : 0.04;
  const end = frames.length ? Math.max(dur, frames[frames.length - 1] + lastDur) : dur;
  const snap = frames.length > 0;
  document.title = `${info.name} · Formora`;

  let active: Tool = (['trim', 'crop', 'compress', 'gif'].includes(tool) ? tool : 'trim') as Tool;
  const st = {
    tin: 0,
    tout: end,
    crop: null as [number, number, number, number] | null,
    format: isAudio ? 'mp3' : active === 'gif' ? 'gif' : 'mp4',
    mute: false,
    height: 0,
    crf: init.config.h264Crf,
    fast: false,
    gifFps: 15,
    gifWidth: 480,
    mp3Kbps: init.config.mp3Kbps,
  };
  if (isAudio && info.probe.formatName.includes('flac')) st.format = 'flac';
  let initial = JSON.stringify(st);
  let saving = false;

  // ───── frames ─────
  /** Index of the frame shown at time `x` (the last frame that started at or before it). */
  const frameAt = (x: number): number => {
    let lo = 0, hi = frames.length - 1;
    while (lo < hi) { const mid = (lo + hi + 1) >> 1; if (frames[mid] <= x + 1e-6) lo = mid; else hi = mid - 1; }
    return lo;
  };
  const bound = (i: number): number => (i >= frames.length ? end : frames[Math.max(0, i)]);
  const snapTime = (x: number, isOut: boolean): number => {
    x = clamp(x, 0, end);
    if (!snap) return Math.round(x * 1000) / 1000;
    if (isOut) {
      // nearest frame boundary, counting the end of the last frame
      let best = end, d = Math.abs(end - x);
      const i = frameAt(x);
      for (const j of [i, i + 1]) { const b = bound(j); if (Math.abs(b - x) < d) { d = Math.abs(b - x); best = b; } }
      return best;
    }
    const i = frameAt(x);
    const next = bound(i + 1);
    return x - frames[i] <= next - x || i + 1 >= frames.length ? frames[i] : next;
  };
  const keyAtOrBefore = (x: number): number => {
    let r = info.keys.length ? info.keys[0] : 0;
    for (const k of info.keys) { if (k <= x + 1e-4) r = k; else break; }
    return r;
  };

  // ───── player ─────
  const video = h('video', { class: 'vd-video', preload: 'auto', playsinline: true, muted: false }) as HTMLVideoElement;
  const vw = v?.width ?? 0;
  const vh = v?.height ?? 0;
  const cropFrame = h('div', { class: 'crop-frame', hidden: true });
  const shade = h('div', { class: 'crop-shade', hidden: true });
  for (const p of ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w']) cropFrame.append(h('i', { class: `hd hd-${p}`, 'data-h': p }));
  cropFrame.append(h('i', { class: 'g g1' }), h('i', { class: 'g g2' }), h('i', { class: 'g g3' }), h('i', { class: 'g g4' }));
  const cropTag = h('div', { class: 'crop-tag num' });
  cropFrame.append(cropTag);
  const veil = h('div', { class: 'vd-veil', hidden: true }, h('span', { id: 'veil-text' }, ''));
  const wave = h('canvas', { class: 'vd-wave-big' }) as HTMLCanvasElement;
  const holder = h('div', { class: 'vd-holder' }, isAudio ? h('div', { class: 'audio-art' }, svg(icons.music, 'ico huge'), wave) : video, shade, cropFrame, veil);
  const stage = h('div', { class: 'vd-stage' }, holder);

  let box = { w: 0, h: 0 };
  const layout = () => {
    if (isAudio) { holder.style.width = '100%'; holder.style.height = '100%'; return; }
    const sw = stage.clientWidth - 24;
    const sh = stage.clientHeight - 24;
    if (sw < 50 || sh < 50 || !vw) return;
    const k = Math.min(sw / vw, sh / vh, 2);
    box = { w: Math.round(vw * k), h: Math.round(vh * k) };
    holder.style.width = `${box.w}px`;
    holder.style.height = `${box.h}px`;
    placeCrop();
  };
  new ResizeObserver(layout).observe(stage);

  const src = (p: string) => convertFileSrc(p);
  const setSrc = (path: string) => { video.src = src(path); video.load(); };
  if (info.playable) setSrc(info.path);
  else {
    veil.hidden = false;
    const txt = veil.querySelector('#veil-text')!;
    txt.textContent = t('vd.preparing', { p: 0 });
    void on<number>('proxy:progress', (p) => { txt.textContent = t('vd.preparing', { p: Math.round(p) }); });
    void on<string>('proxy:done', (p) => { veil.hidden = true; setSrc(p); });
    void on<string>('proxy:failed', (e) => { txt.textContent = `${t('vd.noPreview')} ${e}`; veil.classList.add('bad'); });
    void api.mediaProxy(label);
  }

  // ───── timeline ─────
  const track = h('div', { class: 'tl-track' });
  const thumbs = h('div', { class: 'tl-thumbs' });
  const waveSmall = h('canvas', { class: 'tl-wave' }) as HTMLCanvasElement;
  const dim1 = h('div', { class: 'tl-dim' });
  const dim2 = h('div', { class: 'tl-dim right' });
  const selection = h('div', { class: 'tl-sel' });
  const hIn = h('div', { class: 'tl-handle in', title: `${t('vd.in')} (I)` }, h('i'));
  const hOut = h('div', { class: 'tl-handle out', title: `${t('vd.out')} (O)` }, h('i'));
  const head = h('div', { class: 'tl-head' }, h('i'));
  track.append(thumbs, waveSmall, dim1, dim2, selection, hIn, hOut, head);
  const trackWidth = () => track.clientWidth || 600;
  const xOf = (x: number) => (x / end) * trackWidth();
  const timeAt = (clientX: number) => clamp(((clientX - track.getBoundingClientRect().left) / trackWidth()) * end, 0, end);

  let cur = 0; // playhead, UI time
  const drawTL = () => {
    const w = trackWidth();
    hIn.style.left = `${xOf(st.tin)}px`;
    hOut.style.left = `${xOf(st.tout)}px`;
    selection.style.cssText = `left:${xOf(st.tin)}px;width:${Math.max(2, xOf(st.tout) - xOf(st.tin))}px`;
    dim1.style.width = `${xOf(st.tin)}px`;
    dim2.style.cssText = `left:${xOf(st.tout)}px;width:${Math.max(0, w - xOf(st.tout))}px`;
    head.style.left = `${xOf(cur)}px`;
  };

  const readouts = {
    time: h('span', { class: 'rd-time num' }, ''),
    frame: h('span', { class: 'rd-frame num hint' }, ''),
  };
  const inField = h('input', { class: 'input tf num', 'aria-label': t('vd.in') }) as HTMLInputElement;
  const outField = h('input', { class: 'input tf num', 'aria-label': t('vd.out') }) as HTMLInputElement;
  const keptTag = h('div', { class: 'kept num' });
  const fastNote = h('div', { class: 'hint warn', hidden: true });

  const updateReadouts = () => {
    readouts.time.textContent = `${fmtTime(cur)} / ${fmtTime(end)}`;
    readouts.frame.textContent = snap ? `${t('vd.frame')} ${frameAt(cur) + 1} / ${frames.length}` : '';
    if (document.activeElement !== inField) inField.value = fmtTime(st.tin);
    if (document.activeElement !== outField) outField.value = fmtTime(st.tout);
    const n = snap ? frameAt(st.tout - 1e-6) - frameAt(st.tin) + 1 : 0;
    keptTag.textContent = `${t('vd.kept')}: ${fmtTime(Math.max(0, st.tout - st.tin))}${snap ? ` · ${Math.max(0, n)} ${t('vd.frames')}` : ''}`;
    if (st.fast && info.fastOk) {
      const k = keyAtOrBefore(st.tin);
      fastNote.hidden = Math.abs(k - st.tin) < 1e-3;
      fastNote.textContent = t('vd.fastStart', { time: fmtTime(k) });
    } else fastNote.hidden = true;
    drawTL();
  };

  const seek = (x: number) => {
    cur = clamp(x, 0, end);
    // aim into the middle of the frame so the browser shows exactly this frame
    const i = snap ? frameAt(cur) : 0;
    const aim = snap ? frames[i] + Math.min(0.5 / (fps || 30), (bound(i + 1) - frames[i]) / 2) : cur;
    if (!isAudio || video.src) { try { video.currentTime = aim; } catch { /* not loaded yet */ } }
    updateReadouts();
  };

  let dragging: 'in' | 'out' | 'head' | null = null;
  const setIn = (x: number) => { st.tin = Math.min(snapTime(x, false), Math.max(0, bound(frameAt(st.tout - 1e-6)))); if (st.tin >= st.tout) st.tin = Math.max(0, bound(frameAt(st.tout - 1e-6))); };
  const setOut = (x: number) => { let o = snapTime(x, true); if (o <= st.tin) o = snap ? bound(frameAt(st.tin) + 1) : Math.min(end, st.tin + 0.001); st.tout = o; };
  track.addEventListener('pointerdown', (e) => {
    const tgt = e.target as HTMLElement;
    dragging = tgt.closest('.tl-handle.in') ? 'in' : tgt.closest('.tl-handle.out') ? 'out' : 'head';
    track.setPointerCapture(e.pointerId);
    move(e);
  });
  const move = (e: PointerEvent) => {
    if (!dragging) return;
    const x = timeAt(e.clientX);
    if (dragging === 'in') { setIn(x); seek(st.tin); }
    else if (dragging === 'out') { setOut(x); seek(Math.max(st.tin, snap ? bound(frameAt(st.tout - 1e-6)) : st.tout)); }
    else seek(snap ? frames[frameAt(x)] : x);
  };
  track.addEventListener('pointermove', move);
  track.addEventListener('pointerup', () => { dragging = null; });
  track.addEventListener('pointercancel', () => { dragging = null; });

  const commitField = (el: HTMLInputElement, isOut: boolean) => {
    const x = parseTime(el.value);
    if (x === null) { updateReadouts(); return; }
    if (isOut) setOut(x); else setIn(x);
    el.blur();
    seek(isOut ? Math.max(st.tin, bound(frameAt(st.tout - 1e-6))) : st.tin);
  };
  for (const [el, o] of [[inField, false], [outField, true]] as [HTMLInputElement, boolean][]) {
    el.addEventListener('change', () => commitField(el, o));
    el.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.stopPropagation(); commitField(el, o); } else e.stopPropagation(); });
  }

  // thumbnails and waveform
  const thumbCount = Math.max(6, Math.round(trackWidth() / 90));
  if (!isAudio) {
    for (let i = 0; i < thumbCount; i++) thumbs.append(h('div', { class: 'tl-thumb', id: `th-${i}` }));
    void on<{ i: number; path: string }>('thumb', (m) => {
      const el = document.getElementById(`th-${m.i}`);
      if (el) el.style.backgroundImage = `url("${src(m.path)}")`;
    });
    void api.mediaThumbs(label, thumbCount);
  }
  const drawWave = (peaks: number[], cv: HTMLCanvasElement, color: string) => {
    const dpr = window.devicePixelRatio || 1;
    const w = cv.clientWidth, hh = cv.clientHeight;
    if (!w || !hh) return;
    cv.width = Math.round(w * dpr); cv.height = Math.round(hh * dpr);
    const g = cv.getContext('2d')!;
    g.scale(dpr, dpr);
    g.fillStyle = color;
    const n = Math.floor(w / 2);
    for (let i = 0; i < n; i++) {
      const a = Math.floor((i / n) * peaks.length), b = Math.max(a + 1, Math.floor(((i + 1) / n) * peaks.length));
      let m = 0;
      for (let j = a; j < b && j < peaks.length; j++) m = Math.max(m, peaks[j]);
      const bh = Math.max(1, m * hh * 0.9);
      g.fillRect(i * 2, (hh - bh) / 2, 1.4, bh);
    }
  };
  let peaksData: number[] = [];
  const paintWaves = () => {
    const col = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() || '#e8743b';
    drawWave(peaksData, waveSmall, col);
    drawWave(peaksData, wave, col);
  };
  if (info.probe.audio) {
    void on<{ rate: number; peaks: number[] }>('wave', (m) => { peaksData = m.peaks; paintWaves(); });
    void api.mediaWave(label);
  }

  // ───── transport ─────
  let raf = 0;
  const playBtn = h('button', { class: 'icon-btn boxed big', title: `${t('vd.play')} (Space)`, 'aria-label': t('vd.play'), onclick: () => toggle() }, svg(icons.play));
  const setPlayIcon = (p: boolean) => { playBtn.replaceChildren(svg(p ? icons.pause : icons.play)); };
  const tick = () => {
    cur = clamp(video.currentTime, 0, end);
    if (cur >= st.tout - 1e-3 && !video.paused) { video.pause(); seek(snap ? bound(frameAt(st.tout - 1e-6)) : st.tout); setPlayIcon(false); return; }
    updateReadouts();
    if (!video.paused) raf = requestAnimationFrame(tick);
  };
  const toggle = () => {
    if (video.paused) {
      if (cur >= st.tout - 0.01 || cur < st.tin - 0.01) seek(st.tin);
      void video.play().then(() => { setPlayIcon(true); raf = requestAnimationFrame(tick); }).catch(() => { /* no preview yet */ });
    } else { video.pause(); setPlayIcon(false); cancelAnimationFrame(raf); }
  };
  video.addEventListener('ended', () => { setPlayIcon(false); });
  const step = (n: number) => {
    video.pause(); setPlayIcon(false);
    if (snap) seek(frames[clamp(frameAt(cur) + n, 0, frames.length - 1)]);
    else seek(cur + n * 0.04);
  };
  const jump = (sec: number) => { video.pause(); setPlayIcon(false); seek(snap ? frames[frameAt(clamp(cur + sec, 0, end))] : cur + sec); };

  const mkBtn = (icon: keyof typeof icons, title: string, fn: () => void) => h('button', { class: 'icon-btn boxed', title, 'aria-label': title, onclick: fn }, svg(icons[icon]));
  const transport = h('div', { class: 'vd-transport' },
    mkBtn('stepBack', `${t('vd.prevFrame')} (←)`, () => step(-1)),
    playBtn,
    mkBtn('stepForward', `${t('vd.nextFrame')} (→)`, () => step(1)),
    h('div', { class: 'rd' }, readouts.time, readouts.frame),
    h('div', { class: 'spacer' }),
    h('button', { class: 'btn small', onclick: () => { setIn(cur); updateReadouts(); } }, h('span', { class: 'keycap' }, 'I'), t('vd.setIn')),
    h('button', { class: 'btn small', onclick: () => { setOut(snap ? bound(frameAt(cur) + 1) : cur); updateReadouts(); } }, h('span', { class: 'keycap' }, 'O'), t('vd.setOut')));

  const range = h('div', { class: 'vd-range' },
    h('label', { class: 'tf-l' }, t('vd.in'), inField), h('label', { class: 'tf-l' }, t('vd.out'), outField), keptTag);

  // ───── crop (video) ─────
  const crop = () => st.crop ?? [0, 0, vw, vh];
  const placeCrop = () => {
    const show = active === 'crop' && !isAudio;
    cropFrame.hidden = !show; shade.hidden = !show;
    if (!show || !box.w) return;
    const c = crop();
    const k = box.w / vw;
    const [x, y, w, hh] = [c[0] * k, c[1] * k, c[2] * k, c[3] * k];
    cropFrame.style.cssText = `left:${x}px;top:${y}px;width:${w}px;height:${hh}px`;
    shade.style.cssText = `clip-path:polygon(0 0,100% 0,100% 100%,0 100%,0 0,${x}px ${y}px,${x}px ${y + hh}px,${x + w}px ${y + hh}px,${x + w}px ${y}px,${x}px ${y}px)`;
    cropTag.textContent = `${c[2]} × ${c[3]}`;
    for (const [i, el] of cropFields.entries()) if (document.activeElement !== el) el.value = String(c[i]);
  };
  const even = (n: number) => Math.max(2, Math.round(n / 2) * 2);
  let cdrag: { h: string; start: number[]; px: number; py: number } | null = null;
  cropFrame.addEventListener('pointerdown', (e) => {
    cdrag = { h: (e.target as HTMLElement).dataset.h ?? 'move', start: [...crop()], px: e.clientX, py: e.clientY };
    cropFrame.setPointerCapture(e.pointerId);
    e.preventDefault();
  });
  cropFrame.addEventListener('pointermove', (e) => {
    if (!cdrag) return;
    const k = vw / box.w;
    const dx = (e.clientX - cdrag.px) * k, dy = (e.clientY - cdrag.py) * k;
    let [x, y, w, hh] = cdrag.start;
    if (cdrag.h === 'move') { x = clamp(x + dx, 0, vw - w); y = clamp(y + dy, 0, vh - hh); }
    else {
      let x0 = x, y0 = y, x1 = x + w, y1 = y + hh;
      if (cdrag.h.includes('w')) x0 = clamp(x0 + dx, 0, x1 - 16);
      if (cdrag.h.includes('e')) x1 = clamp(x1 + dx, x0 + 16, vw);
      if (cdrag.h.includes('n')) y0 = clamp(y0 + dy, 0, y1 - 16);
      if (cdrag.h.includes('s')) y1 = clamp(y1 + dy, y0 + 16, vh);
      x = x0; y = y0; w = x1 - x0; hh = y1 - y0;
    }
    st.crop = [Math.round(x / 2) * 2, Math.round(y / 2) * 2, even(w), even(hh)];
    placeCrop();
  });
  const cropEnd = () => { cdrag = null; };
  cropFrame.addEventListener('pointerup', cropEnd);
  cropFrame.addEventListener('pointercancel', cropEnd);
  const cropFields = ['x', 'y', 'w', 'h'].map((n, i) => {
    const el = h('input', { class: 'input num-in', type: 'number', min: 0, 'aria-label': n.toUpperCase() }) as HTMLInputElement;
    el.addEventListener('change', () => {
      const c = [...crop()];
      c[i] = Math.max(i > 1 ? 16 : 0, Math.round(Number(el.value)) || 0);
      c[2] = Math.min(c[2], vw - c[0]); c[3] = Math.min(c[3], vh - c[1]);
      st.crop = [c[0], c[1], even(c[2]), even(c[3])];
      placeCrop();
    });
    el.addEventListener('keydown', (e) => e.stopPropagation());
    return el;
  });
  const ratioCrop = (r: number) => {
    let w = vw, hh = vw / r;
    if (hh > vh) { hh = vh; w = vh * r; }
    st.crop = [Math.round((vw - w) / 4) * 2, Math.round((vh - hh) / 4) * 2, even(w), even(hh)];
    placeCrop();
  };

  // ───── side panel ─────
  const side = h('aside', { class: 'ph-side' });
  const tabs = h('div', { class: 'segmented tabs' });
  const toolBox = h('div', { class: 'ph-tool' });
  const outBox = h('div', { class: 'ph-out' });
  side.append(tabs, toolBox, outBox);

  const drawTool = () => {
    if (active === 'trim') {
      toolBox.replaceChildren(h('p', { class: 'hint' }, isAudio ? t('vd.trimHintAudio') : t('vd.trimHint')),
        h('div', { class: 'keys' }, ...[['Space', t('vd.play')], ['← →', t('vd.keyFrame')], ['Shift ← →', t('vd.keySecond')], ['J K L', t('vd.keyJkl')], ['I O', t('vd.keyIo')], ['Home End', t('vd.keyEnds')]].map(([k, d]) => h('div', { class: 'key-row' }, h('span', { class: 'keycap' }, k), h('span', { class: 'hint' }, d)))));
    } else if (active === 'crop') {
      toolBox.replaceChildren(
        h('div', { class: 'sec-title' }, t('vd.cropArea')),
        h('div', { class: 'wh4' }, ...['X', 'Y', 'W', 'H'].map((n, i) => h('label', { class: 'mini-l' }, n, cropFields[i]))),
        h('div', { class: 'chips-btn' },
          h('button', { class: 'chip-b', onclick: () => { st.crop = null; placeCrop(); } }, t('ph.resetCrop')),
          ...([['1:1', 1], ['4:3', 4 / 3], ['16:9', 16 / 9], ['9:16', 9 / 16]] as [string, number][]).map(([n, r]) => h('button', { class: 'chip-b', onclick: () => ratioCrop(r) }, n))),
        h('p', { class: 'hint' }, t('vd.cropHint')));
    } else if (active === 'compress') {
      const val = h('span', { class: 'range-val num' }, String(st.crf));
      toolBox.replaceChildren(
        h('div', { class: 'sec-title' }, t('vd.quality')),
        h('div', { class: 'range-box' }, slider(14, 34, st.crf, (x) => { st.crf = x; val.textContent = String(x); }).el, val),
        h('p', { class: 'hint' }, t('vd.crfHint')),
        h('div', { class: 'sec-title' }, t('vd.height')),
        seg(st.height, [{ v: 0, label: t('vd.original') }, { v: 1080, label: '1080p' }, { v: 720, label: '720p' }, { v: 480, label: '480p' }], (x) => { st.height = x; }));
    } else {
      toolBox.replaceChildren(
        h('div', { class: 'sec-title' }, t('vd.gifFps')),
        seg(st.gifFps, [10, 15, 20, 25].map((x) => ({ v: x, label: String(x) })), (x) => { st.gifFps = x; }),
        h('div', { class: 'sec-title' }, t('vd.gifWidth')),
        seg(st.gifWidth, [320, 480, 640, 800].map((x) => ({ v: x, label: `${x}` })), (x) => { st.gifWidth = x; }),
        h('p', { class: 'hint' }, t('vd.gifHint')));
    }
  };

  const drawOut = () => {
    const formats = isAudio ? AUDIO_FORMATS : VIDEO_FORMATS;
    outBox.replaceChildren(...[
      h('div', { class: 'sec-title' }, t('ph.format')),
      seg(st.format, formats.map((f) => ({ v: f, label: f.toUpperCase() })), (f) => { st.format = f; drawOut(); }),
      !isAudio && st.format !== 'mp3' && info.probe.audio ? h('label', { class: 'check-row' }, ((): HTMLElement => { const sw = h('span', { class: 'switch' }, h('input', { type: 'checkbox', checked: st.mute, onchange: (e: Event) => { st.mute = (e.target as HTMLInputElement).checked; } }), h('span')); return sw; })(), h('span', null, t('vd.mute'))) : null,
      info.fastOk && st.format !== 'gif' && st.format !== 'mp3' && !isAudio
        ? h('div', null,
          h('div', { class: 'sec-title' }, t('vd.mode')),
          seg(st.fast ? 'fast' : 'exact', [{ v: 'exact', label: t('vd.exact') }, { v: 'fast', label: t('vd.fast') }], (m) => { st.fast = m === 'fast'; updateReadouts(); }),
          h('p', { class: 'hint' }, st.fast ? t('vd.fastHint') : t('vd.exactHint')))
        : null,
      fastNote,
      info.probe.formatName && !info.fastOk && !isAudio ? h('p', { class: 'hint' }, t('vd.noFast')) : null,
    ].filter((x): x is HTMLElement => x !== null));
  };

  const drawTabs = () => {
    const names: Tool[] = isAudio ? ['trim'] : ['trim', 'crop', 'compress', 'gif'];
    tabs.replaceChildren(...names.map((k) => h('button', { class: `seg${k === active ? ' active' : ''}`, onclick: () => { active = k; if (k === 'gif' && st.format !== 'gif') st.format = 'gif'; else if (k !== 'gif' && st.format === 'gif') st.format = 'mp4'; refresh(); } }, t(`edit.${k}` as 'edit.trim'))));
    if (isAudio) tabs.hidden = true;
  };
  const refresh = () => { drawTabs(); drawTool(); drawOut(); placeCrop(); updateReadouts(); };

  // ───── save ─────
  const specOf = (): MediaSpec => {
    const cutIn = st.tin > 0.0005 ? st.tin : null;
    const cutOut = st.tout < end - 0.0005 ? st.tout : null;
    const gif = st.format === 'gif';
    const fast = st.fast && info.fastOk && !gif && st.format !== 'mp3' && !isAudio;
    const c = st.crop && (st.crop[0] || st.crop[1] || st.crop[2] < vw || st.crop[3] < vh) ? st.crop : null;
    return {
      format: st.format, cutIn, cutOut, fast, keyframe: fast && cutIn !== null ? keyAtOrBefore(cutIn) : null,
      crop: c, mute: st.mute, maxHeight: st.height || null, crf: !fast && !isAudio && active === 'compress' ? st.crf : null,
      mp3Kbps: st.mp3Kbps, gifFps: gif ? st.gifFps : null, gifWidth: gif ? st.gifWidth : null,
    };
  };
  const dirty = () => JSON.stringify(st) !== initial;
  const close = async () => {
    if (dirty() && !(await confirmDialog(t('ed.discard'), t('ed.discardYes'), t('ed.keep'), true))) return;
    void api.closeWindow(label);
  };
  const save = async (as: boolean) => {
    if (saving) return;
    let dest: string | null = null;
    if (as) {
      dest = await api.pickSave(`${info.name.replace(/\.[^.]+$/, '')}_edit`, st.format);
      if (!dest) return;
    }
    saving = true;
    try { await api.mediaSave(label, specOf(), dest); initial = JSON.stringify(st); void api.closeWindow(label); }
    catch (e) { saving = false; toast(String(e)); }
  };

  root.append(
    titlebar({ title: info.name, onClose: () => void close(), maximize: true }),
    h('div', { class: 'vd-main' },
      h('div', { class: 'vd-left' }, stage, transport, h('div', { class: 'tl-wrap' }, track), range),
      side),
    h('footer', { class: 'ed-foot' },
      h('span', { class: 'hint num' }, `${v ? `${v.width} × ${v.height} · ${fps.toFixed(fps % 1 ? 2 : 0)} fps · ` : ''}${fmtBytes(info.size)}${info.variable ? ` · ${t('vd.vfr')}` : ''}`),
      h('div', { class: 'spacer' }),
      h('button', { class: 'btn', onclick: () => void save(true) }, svg(icons.saveAll), t('ed.saveAs')),
      h('button', { class: 'btn primary', onclick: () => void save(false) }, svg(icons.save), t('ed.save'))));

  window.addEventListener('keydown', (e) => {
    const tgt = e.target as HTMLElement;
    if (tgt.tagName === 'INPUT' && (tgt as HTMLInputElement).type !== 'range') return;
    if (tgt.closest('.modal')) return;
    const k = e.key;
    if (k === 'Escape') { void close(); return; }
    if (k === ' ') { e.preventDefault(); toggle(); }
    else if (k === 'ArrowLeft') { e.preventDefault(); e.shiftKey ? jump(-1) : step(-1); }
    else if (k === 'ArrowRight') { e.preventDefault(); e.shiftKey ? jump(1) : step(1); }
    else if (k === 'j' || k === 'J') jump(-1);
    else if (k === 'l' || k === 'L') jump(1);
    else if (k === 'k' || k === 'K') { video.pause(); setPlayIcon(false); }
    else if (k === 'i' || k === 'I') { setIn(cur); updateReadouts(); }
    else if (k === 'o' || k === 'O') { setOut(snap ? bound(frameAt(cur) + 1) : cur); updateReadouts(); }
    else if (k === 'Home') seek(0);
    else if (k === 'End') seek(snap ? frames[frames.length - 1] : end);
    else if (k === 'Enter' && tgt.tagName !== 'BUTTON') void save(false);
  });
  video.addEventListener('seeked', () => { updateReadouts(); });
  video.addEventListener('loadedmetadata', () => { seek(0); });
  window.addEventListener('resize', () => { drawTL(); paintWaves(); });

  refresh();
  layout();
  seek(0);
  document.documentElement.setAttribute('data-ready', '1');
}
