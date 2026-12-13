// Photo editor: crop and rotate, resize, compress. The page shows a preview of at most 2200 px and edits fractions
// and sizes; the real work happens in Rust on the full-resolution original.
import { api, type PhotoInfo, type PhotoSpec } from '../api';
import { boot, clamp, confirmDialog, debounce, fmtBytes, init, seg, slider, titlebar, toast, winLabel } from '../common';
import { h, svg } from '../dom';
import { icons } from '../icons';
import { t } from '../i18n';

type Tool = 'crop' | 'resize' | 'compress';
type Rect = [number, number, number, number];

interface State {
  flipH: boolean;
  flipV: boolean;
  turns: number;
  angle: number;
  crop: Rect | null;
  sx: number;
  sy: number;
  lock: boolean;
  aspect: string;
  format: string;
  quality: number;
}

const ASPECTS: [string, number | null][] = [['free', null], ['orig', 0], ['1:1', 1], ['4:3', 4 / 3], ['3:2', 3 / 2], ['16:9', 16 / 9], ['9:16', 9 / 16]];
const FORMATS = ['jpg', 'png', 'webp', 'bmp', 'tiff'];

export async function mountPhoto(tool: string): Promise<void> {
  await boot(false);
  const label = winLabel();
  const root = document.getElementById('app')!;
  const info: PhotoInfo = await api.photoOpen(label);
  document.title = `${info.name} · Formora`;

  const srcFormat = FORMATS.includes(info.ext) ? info.ext : info.hasAlpha ? 'png' : 'jpg';
  const fresh = (): State => ({ flipH: false, flipV: false, turns: 0, angle: 0, crop: null, sx: 1, sy: 1, lock: true, aspect: 'free', format: srcFormat, quality: srcFormat === 'webp' ? init.config.webpQuality : init.config.jpgQuality });
  let s = fresh();
  const undo: string[] = [];
  const redo: string[] = [];
  let saved = JSON.stringify(s);
  let active: Tool = (['crop', 'resize', 'compress'].includes(tool) ? tool : 'crop') as Tool;

  const dirty = () => JSON.stringify(s) !== saved;
  const commit = () => { undo.push(JSON.stringify(prev)); redo.length = 0; prev = structuredClone(s); refresh(); };
  let prev: State = structuredClone(s);
  const restore = (json: string) => { s = JSON.parse(json); prev = structuredClone(s); refresh(true); };

  // ───── geometry ─────
  const tdim = (): [number, number] => (s.turns % 2 ? [info.height, info.width] : [info.width, info.height]);
  const cropPx = (): [number, number] => {
    const [tw, th] = tdim();
    const c = s.crop ?? [0, 0, 1, 1];
    return [Math.max(1, Math.round(c[2] * tw)), Math.max(1, Math.round(c[3] * th))];
  };
  const outSize = (): [number, number] => {
    const [cw, ch] = cropPx();
    return [Math.max(1, Math.round(cw * s.sx)), Math.max(1, Math.round(ch * s.sy))];
  };
  const spec = (): PhotoSpec => {
    const crop = s.crop && (s.crop[0] > 0.0005 || s.crop[1] > 0.0005 || s.crop[2] < 0.9995 || s.crop[3] < 0.9995) ? s.crop : null;
    const resized = Math.abs(s.sx - 1) > 1e-6 || Math.abs(s.sy - 1) > 1e-6;
    return { flipH: s.flipH, flipV: s.flipV, turns: s.turns, angle: s.angle, crop, resize: resized ? outSize() : null, format: s.format, quality: s.format === 'jpg' || s.format === 'webp' ? s.quality : null };
  };

  // ───── stage ─────
  const canvas = h('canvas', { class: 'ph-canvas' }) as HTMLCanvasElement;
  const frame = h('div', { class: 'crop-frame', hidden: true });
  const shade = h('div', { class: 'crop-shade' });
  for (const p of ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w']) frame.append(h('i', { class: `hd hd-${p}`, 'data-h': p }));
  frame.append(h('i', { class: 'g g1' }), h('i', { class: 'g g2' }), h('i', { class: 'g g3' }), h('i', { class: 'g g4' }));
  const sizeTag = h('div', { class: 'crop-tag num' });
  frame.append(sizeTag);
  const holder = h('div', { class: 'ph-holder' }, canvas, shade, frame);
  const stage = h('div', { class: 'ph-stage' }, holder);

  let bitmap: ImageBitmap | null = null;
  let disp = 1; // CSS pixels per original pixel
  let box = { w: 0, h: 0 };

  const draw = () => {
    if (!bitmap) return;
    const [tw, th] = tdim();
    const sw = stage.clientWidth - 48;
    const sh = stage.clientHeight - 48;
    if (sw < 50 || sh < 50) return;
    disp = Math.min(sw / tw, sh / th, 1.5);
    box = { w: Math.round(tw * disp), h: Math.round(th * disp) };
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(box.w * dpr);
    canvas.height = Math.round(box.h * dpr);
    canvas.style.width = `${box.w}px`;
    canvas.style.height = `${box.h}px`;
    holder.style.width = `${box.w}px`;
    holder.style.height = `${box.h}px`;
    const ctx = canvas.getContext('2d')!;
    ctx.imageSmoothingQuality = 'high';
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.save();
    ctx.translate(canvas.width / 2, canvas.height / 2);
    ctx.rotate((s.angle * Math.PI) / 180);
    ctx.rotate((s.turns * Math.PI) / 2);
    ctx.scale(s.flipH ? -1 : 1, s.flipV ? -1 : 1);
    const k = dpr * disp * (info.width / bitmap.width);
    ctx.drawImage(bitmap, (-bitmap.width * k) / 2, (-bitmap.height * k) / 2, bitmap.width * k, bitmap.height * k);
    ctx.restore();
    placeFrame();
  };

  const placeFrame = () => {
    const show = active === 'crop';
    frame.hidden = !show;
    shade.hidden = !show;
    if (!show) return;
    const c = s.crop ?? [0, 0, 1, 1];
    const [x, y, w, hh] = [c[0] * box.w, c[1] * box.h, c[2] * box.w, c[3] * box.h];
    frame.style.cssText = `left:${x}px;top:${y}px;width:${w}px;height:${hh}px`;
    shade.style.cssText = `clip-path:polygon(0 0,100% 0,100% 100%,0 100%,0 0,${x}px ${y}px,${x}px ${y + hh}px,${x + w}px ${y + hh}px,${x + w}px ${y}px,${x}px ${y}px)`;
    const [pw, ph] = cropPx();
    sizeTag.textContent = `${pw} × ${ph}`;
  };

  const ratioOf = (): number | null => {
    const a = ASPECTS.find((x) => x[0] === s.aspect);
    if (!a || a[1] === null) return null;
    if (a[1] === 0) { const [tw, th] = tdim(); return tw / th; }
    return a[1];
  };

  // crop dragging: handle or move; the rectangle stays inside the picture and keeps the ratio if locked
  let drag: { h: string; start: Rect; px: number; py: number } | null = null;
  frame.addEventListener('pointerdown', (e) => {
    const handle = (e.target as HTMLElement).dataset.h ?? 'move';
    drag = { h: handle, start: [...(s.crop ?? [0, 0, 1, 1])] as Rect, px: e.clientX, py: e.clientY };
    frame.setPointerCapture(e.pointerId);
    e.preventDefault();
  });
  frame.addEventListener('pointermove', (e) => {
    if (!drag) return;
    const [tw, th] = tdim();
    const dx = (e.clientX - drag.px) / box.w;
    const dy = (e.clientY - drag.py) / box.h;
    let [x, y, w, hh] = drag.start;
    const minW = 12 / box.w;
    const minH = 12 / box.h;
    if (drag.h === 'move') {
      x = clamp(x + dx, 0, 1 - w);
      y = clamp(y + dy, 0, 1 - hh);
    } else {
      let x0 = x, y0 = y, x1 = x + w, y1 = y + hh;
      if (drag.h.includes('w')) x0 = clamp(x0 + dx, 0, x1 - minW);
      if (drag.h.includes('e')) x1 = clamp(x1 + dx, x0 + minW, 1);
      if (drag.h.includes('n')) y0 = clamp(y0 + dy, 0, y1 - minH);
      if (drag.h.includes('s')) y1 = clamp(y1 + dy, y0 + minH, 1);
      const r = ratioOf();
      if (r) {
        // pixel ratio: (w * tw) / (h * th) = r
        const fixW = drag.h.length === 2 || drag.h === 'e' || drag.h === 'w';
        let nw = x1 - x0;
        let nh = y1 - y0;
        if (fixW) nh = (nw * tw) / r / th; else nw = (nh * th * r) / tw;
        // keep inside the picture: shrink both when the grown side overflows
        const anchorX = drag.h.includes('w') ? x1 : x0;
        const anchorY = drag.h.includes('n') ? y1 : y0;
        const maxW = drag.h.includes('w') ? anchorX : 1 - anchorX;
        const maxH = drag.h.includes('n') ? anchorY : 1 - anchorY;
        const k = Math.min(1, maxW / nw, maxH / nh);
        nw *= k; nh *= k;
        if (drag.h === 'n' || drag.h === 's') { const cx = (drag.start[0] + drag.start[2] / 2); x0 = clamp(cx - nw / 2, 0, 1 - nw); x1 = x0 + nw; } else if (drag.h.includes('w')) x0 = x1 - nw; else x1 = x0 + nw;
        if (drag.h === 'e' || drag.h === 'w') { const cy = (drag.start[1] + drag.start[3] / 2); y0 = clamp(cy - nh / 2, 0, 1 - nh); y1 = y0 + nh; } else if (drag.h.includes('n')) y0 = y1 - nh; else y1 = y0 + nh;
      }
      x = x0; y = y0; w = x1 - x0; hh = y1 - y0;
    }
    s.crop = [x, y, w, hh];
    placeFrame();
    syncFields();
  });
  const endDrag = () => { if (drag) { drag = null; commit(); } };
  frame.addEventListener('pointerup', endDrag);
  frame.addEventListener('pointercancel', endDrag);

  const applyAspect = () => {
    const r = ratioOf();
    if (!r) return;
    const [tw, th] = tdim();
    const c = s.crop ?? [0, 0, 1, 1];
    // largest rectangle of this ratio inside the current one, same centre
    let w = c[2] * tw;
    let hh = w / r;
    if (hh > c[3] * th) { hh = c[3] * th; w = hh * r; }
    const fw = w / tw, fh = hh / th;
    s.crop = [clamp(c[0] + c[2] / 2 - fw / 2, 0, 1 - fw), clamp(c[1] + c[3] / 2 - fh / 2, 0, 1 - fh), fw, fh];
  };

  // ───── side panel ─────
  const side = h('aside', { class: 'ph-side' });
  const tabs = h('div', { class: 'segmented tabs' });
  const body = h('div', { class: 'ph-tool' });
  const outBox = h('div', { class: 'ph-out' });
  side.append(tabs, body, outBox);

  const numField = (value: number, onset: (v: number) => void, min = 1, max = 20000) => {
    const el = h('input', { class: 'input num-in', type: 'number', min, max, value }) as HTMLInputElement;
    el.addEventListener('change', () => { const v = Math.round(Number(el.value)); if (Number.isFinite(v) && v >= min) { onset(Math.min(max, v)); commit(); } else refresh(true); });
    return el;
  };
  let wIn: HTMLInputElement | null = null;
  let hIn: HTMLInputElement | null = null;
  let cwIn: HTMLInputElement | null = null;
  let chIn: HTMLInputElement | null = null;
  const syncFields = () => {
    const [ow, oh] = outSize();
    if (wIn && document.activeElement !== wIn) wIn.value = String(ow);
    if (hIn && document.activeElement !== hIn) hIn.value = String(oh);
    const [cw, ch] = cropPx();
    if (cwIn && document.activeElement !== cwIn) cwIn.value = String(cw);
    if (chIn && document.activeElement !== chIn) chIn.value = String(ch);
  };

  const iconBtn = (icon: keyof typeof icons, title: string, fn: () => void, extra = '') =>
    h('button', { class: `icon-btn boxed ${extra}`, title, 'aria-label': title, onclick: fn }, svg(icons[icon]));

  const drawCropTool = () => {
    const [cw, ch] = cropPx();
    cwIn = numField(cw, (v) => setCropPx(v, null));
    chIn = numField(ch, (v) => setCropPx(null, v));
    body.replaceChildren(
      h('div', { class: 'sec-title' }, t('ph.aspect')),
      h('div', { class: 'chips-btn' }, ...ASPECTS.map(([id]) => h('button', { class: `chip-b${s.aspect === id ? ' on' : ''}`, onclick: () => { s.aspect = id; applyAspect(); commit(); } }, id === 'free' ? t('ph.free') : id === 'orig' ? t('ph.original') : id))),
      h('div', { class: 'sec-title' }, t('ph.cropSize')),
      h('div', { class: 'wh' }, cwIn, h('span', { class: 'x' }, '×'), chIn, h('span', { class: 'hint' }, 'px')),
      h('div', { class: 'sec-title' }, t('ph.rotate')),
      h('div', { class: 'btn-row' },
        iconBtn('rotateCcw', t('ph.rotL'), () => { s.turns = (s.turns + 3) % 4; s.crop = null; commit(); }),
        iconBtn('rotateCw', t('ph.rotR'), () => { s.turns = (s.turns + 1) % 4; s.crop = null; commit(); }),
        iconBtn('flipH', t('ph.flipH'), () => { if (s.turns % 2) s.flipV = !s.flipV; else s.flipH = !s.flipH; if (s.crop) s.crop = [1 - s.crop[0] - s.crop[2], s.crop[1], s.crop[2], s.crop[3]]; commit(); }),
        iconBtn('flipV', t('ph.flipV'), () => { if (s.turns % 2) s.flipH = !s.flipH; else s.flipV = !s.flipV; if (s.crop) s.crop = [s.crop[0], 1 - s.crop[1] - s.crop[3], s.crop[2], s.crop[3]]; commit(); })),
      h('div', { class: 'sec-title' }, t('ph.straighten')),
      (() => {
        const val = h('span', { class: 'range-val num' }, `${s.angle.toFixed(1)}°`);
        const r = slider(-45, 45, s.angle, (v) => { s.angle = v; val.textContent = `${v.toFixed(1)}°`; draw(); }, () => commit(), 0.5);
        return h('div', { class: 'range-box' }, r.el, val);
      })(),
      h('div', { class: 'btn-row' }, h('button', { class: 'btn small quiet', onclick: () => { s.crop = null; s.angle = 0; s.aspect = 'free'; commit(); } }, svg(icons.undo), t('ph.resetCrop'))),
    );
  };

  function setCropPx(w: number | null, hh: number | null) {
    const [tw, th] = tdim();
    const c = s.crop ?? [0, 0, 1, 1];
    let fw = w !== null ? clamp(w / tw, 12 / box.w, 1) : c[2];
    let fh = hh !== null ? clamp(hh / th, 12 / box.h, 1) : c[3];
    const r = ratioOf();
    if (r) { if (w !== null) fh = (fw * tw) / r / th; else fw = (fh * th * r) / tw; }
    fw = Math.min(fw, 1); fh = Math.min(fh, 1);
    s.crop = [clamp(c[0], 0, 1 - fw), clamp(c[1], 0, 1 - fh), fw, fh];
  }

  const drawResizeTool = () => {
    const [ow, oh] = outSize();
    wIn = numField(ow, (v) => { const [cw] = cropPx(); s.sx = v / cw; if (s.lock) s.sy = s.sx; }, 1, 16384);
    hIn = numField(oh, (v) => { const [, ch] = cropPx(); s.sy = v / ch; if (s.lock) s.sx = s.sy; }, 1, 16384);
    const lockBtn = h('button', { class: `icon-btn boxed${s.lock ? ' on' : ''}`, title: t('ph.lock'), 'aria-label': t('ph.lock'), 'aria-pressed': s.lock, onclick: () => { s.lock = !s.lock; if (s.lock) s.sy = s.sx; commit(); } }, svg(s.lock ? icons.lock : icons.unlock));
    const pct = [25, 50, 75, 100].map((p) => h('button', { class: `chip-b${s.lock && Math.abs(s.sx * 100 - p) < 0.5 ? ' on' : ''}`, onclick: () => { s.sx = s.sy = p / 100; commit(); } }, `${p}%`));
    body.replaceChildren(
      h('div', { class: 'sec-title' }, t('ph.size')),
      h('div', { class: 'wh' }, wIn, lockBtn, hIn, h('span', { class: 'hint' }, 'px')),
      h('div', { class: 'sec-title' }, t('ph.percent')),
      h('div', { class: 'chips-btn' }, ...pct),
      h('p', { class: 'hint' }, t('ph.resizeHint', { w: cropPx()[0], h: cropPx()[1] })),
    );
  };

  const drawCompressTool = () => {
    const lossy = s.format === 'jpg' || s.format === 'webp';
    const val = h('span', { class: 'range-val num' }, String(s.quality));
    body.replaceChildren(
      h('div', { class: 'sec-title' }, t('ph.quality')),
      lossy
        ? h('div', { class: 'range-box' }, slider(40, 100, s.quality, (v) => { s.quality = v; val.textContent = String(v); estimate(); }, () => commit()).el, val)
        : h('p', { class: 'hint' }, t('ph.lossless')),
      h('p', { class: 'hint' }, t('ph.compressHint')),
    );
  };

  const drawOut = () => {
    outBox.replaceChildren(
      h('div', { class: 'sec-title' }, t('ph.format')),
      seg(s.format, FORMATS.map((f) => ({ v: f, label: f.toUpperCase() })), (v) => { s.format = v; if (v === 'webp') s.quality = Math.min(100, s.quality); commit(); }),
      h('div', { class: 'est' }, h('span', { class: 'est-label' }, t('ph.result')), h('span', { id: 'est-size', class: 'num' }, '…'), h('span', { class: 'hint num', id: 'est-dim' }, '')),
    );
  };

  const estimate = debounce(() => {
    const el = document.getElementById('est-size');
    const dim = document.getElementById('est-dim');
    if (dim) { const [w, hh] = outSize(); dim.textContent = `${w} × ${hh}`; }
    if (!el) return;
    el.textContent = '…';
    const mine = JSON.stringify(spec());
    void api.photoEstimate(label, spec()).then((n) => {
      if (mine !== JSON.stringify(spec())) return;
      el.textContent = `≈ ${fmtBytes(n)}`;
      const was = document.getElementById('est-was');
      if (was) was.textContent = `${t('ph.was')} ${fmtBytes(info.size)}`;
    }).catch(() => { el.textContent = '—'; });
  }, 220);

  const drawTabs = () => {
    tabs.replaceChildren(
      ...(['crop', 'resize', 'compress'] as Tool[]).map((k) => h('button', { class: `seg${k === active ? ' active' : ''}`, onclick: () => { active = k; refresh(true); } }, t(`edit.${k}` as 'edit.crop'))),
    );
  };

  function refresh(rebuild = true) {
    drawTabs();
    if (rebuild) {
      if (active === 'crop') drawCropTool(); else if (active === 'resize') drawResizeTool(); else drawCompressTool();
      drawOut();
    }
    draw();
    syncFields();
    estimate();
    undoBtn.disabled = undo.length === 0;
    redoBtn.disabled = redo.length === 0;
  }

  // ───── title bar, actions ─────
  const undoBtn = h('button', { class: 'tb-btn', title: `${t('ed.undo')} (Ctrl+Z)`, 'aria-label': t('ed.undo'), onclick: () => { const j = undo.pop(); if (j) { redo.push(JSON.stringify(s)); restore(j); } } }, svg(icons.undo)) as HTMLButtonElement;
  const redoBtn = h('button', { class: 'tb-btn', title: `${t('ed.redo')} (Ctrl+Y)`, 'aria-label': t('ed.redo'), onclick: () => { const j = redo.pop(); if (j) { undo.push(JSON.stringify(s)); restore(j); } } }, svg(icons.redo)) as HTMLButtonElement;

  const close = async () => {
    if (dirty() && !(await confirmDialog(t('ed.discard'), t('ed.discardYes'), t('ed.keep'), true))) return;
    void api.closeWindow(label);
  };
  let saving = false;
  const save = async (as: boolean) => {
    if (saving) return;
    let dest: string | null = null;
    if (as) {
      dest = await api.pickSave(`${info.name.replace(/\.[^.]+$/, '')}_edit`, s.format);
      if (!dest) return;
    }
    saving = true;
    try {
      await api.photoSave(label, spec(), dest);
      saved = JSON.stringify(s);
      void api.closeWindow(label);
    } catch (e) {
      saving = false;
      toast(String(e));
    }
  };

  root.append(
    titlebar({ title: info.name, actions: [undoBtn, redoBtn], onClose: () => void close(), maximize: true }),
    h('div', { class: 'ph-main' }, stage, side),
    h('footer', { class: 'ed-foot' },
      h('span', { class: 'hint num' }, `${info.width} × ${info.height} · ${fmtBytes(info.size)} · `, h('span', { id: 'est-was' }, '')),
      h('div', { class: 'spacer' }),
      h('button', { class: 'btn', onclick: () => void save(true) }, svg(icons.saveAll), t('ed.saveAs')),
      h('button', { class: 'btn primary', onclick: () => void save(false) }, svg(icons.save), t('ed.save'))),
  );

  window.addEventListener('keydown', (e) => {
    const typing = (e.target as HTMLElement).tagName === 'INPUT';
    if (e.key === 'Escape') { void close(); return; }
    if (e.ctrlKey && e.key.toLowerCase() === 'z') { e.preventDefault(); undoBtn.click(); }
    else if (e.ctrlKey && (e.key.toLowerCase() === 'y' || (e.shiftKey && e.key.toLowerCase() === 'z'))) { e.preventDefault(); redoBtn.click(); }
    else if (e.key === 'Enter' && !(e.target as HTMLElement).closest('.modal') && (e.target as HTMLElement).tagName !== 'BUTTON') { if (typing) (e.target as HTMLElement).blur(); void save(false); }
  });
  new ResizeObserver(() => draw()).observe(stage);

  const bytes = await api.photoPreview(label, 2200);
  const png = bytes[0] === 0x89;
  bitmap = await createImageBitmap(new Blob([bytes], { type: png ? 'image/png' : 'image/jpeg' }));
  refresh(true);
  const was = document.getElementById('est-was');
  if (was) was.textContent = '';
  document.documentElement.setAttribute('data-ready', '1');
}
