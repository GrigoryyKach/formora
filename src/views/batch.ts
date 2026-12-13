// Several files at once: Resize (percent) and Compress (quality). Results are written as `name_edit.ext`.
import { api, type Lists } from '../api';
import { boot, seg, slider, titlebar, toast, winLabel, init } from '../common';
import { h, svg } from '../dom';
import { icons } from '../icons';
import { t } from '../i18n';

export async function mountBatch(tool: string, kind: 'image' | 'video' | 'audio' | null): Promise<void> {
  await boot(false);
  const label = winLabel();
  const root = document.getElementById('app')!;
  const session = await api.editorInit(label);
  const files = session.files;
  document.title = 'Formora';
  let op = tool === 'compress' ? 'compress' : 'resize';
  let percent = 50;
  let quality = init.config.jpgQuality;
  let crf = 28;
  let height = 0;
  const isVideo = kind === 'video';

  const main = h('main', { class: 'batch-body' });
  const draw = () => {
    const list = h('div', { class: 'batch-files' }, ...files.slice(0, 6).map((f) => h('span', { class: 'chip', title: f.path }, f.name)), files.length > 6 ? h('span', { class: 'chip more' }, `+${files.length - 6}`) : null);
    const ops = isVideo ? [{ v: 'compress', label: t('edit.compress') }] : [{ v: 'resize', label: t('edit.resize') }, { v: 'compress', label: t('edit.compress') }];
    if (isVideo) op = 'compress';
    let controls: HTMLElement;
    if (op === 'resize') {
      const val = h('span', { class: 'range-val num' }, `${percent}%`);
      controls = h('div', null, h('div', { class: 'sec-title' }, t('ph.percent')), h('div', { class: 'range-box' }, slider(10, 100, percent, (x) => { percent = x; val.textContent = `${x}%`; }).el, val));
    } else if (isVideo) {
      const val = h('span', { class: 'range-val num' }, String(crf));
      controls = h('div', null,
        h('div', { class: 'sec-title' }, t('vd.quality')), h('div', { class: 'range-box' }, slider(14, 34, crf, (x) => { crf = x; val.textContent = String(x); }).el, val),
        h('div', { class: 'sec-title' }, t('vd.height')), seg(height, [{ v: 0, label: t('vd.original') }, { v: 1080, label: '1080p' }, { v: 720, label: '720p' }, { v: 480, label: '480p' }], (x) => { height = x; }));
    } else {
      const val = h('span', { class: 'range-val num' }, String(quality));
      controls = h('div', null, h('div', { class: 'sec-title' }, t('ph.quality')), h('div', { class: 'range-box' }, slider(40, 100, quality, (x) => { quality = x; val.textContent = String(x); }).el, val), h('p', { class: 'hint' }, t('batch.qualityHint')));
    }
    main.replaceChildren(...[
      h('div', { class: 'dlg-title' }, t('batch.title', { n: files.length })), list,
      ops.length > 1 ? seg(op, ops, (v) => { op = v; draw(); }) : null,
      controls,
      h('p', { class: 'hint' }, t('batch.note')),
      h('div', { class: 'modal-actions' },
        h('button', { class: 'btn', onclick: () => void api.closeWindow(label) }, t('dlg.cancel')),
        h('button', { class: 'btn primary', onclick: () => void run() }, svg(icons.check), t('batch.run'))),
    ].filter((x): x is HTMLElement => x !== null));
  };
  const run = async () => {
    try {
      await api.batchRun(files.map((f) => f.path), { op, percent, quality, maxHeight: height || null, crf });
      void api.closeWindow(label);
    } catch (e) { toast(String(e)); }
  };
  root.append(titlebar({ title: 'Formora', minimize: false }), main);
  window.addEventListener('keydown', (e) => { if (e.key === 'Escape') void api.closeWindow(label); if (e.key === 'Enter') void run(); });
  draw();
}

export type { Lists };
