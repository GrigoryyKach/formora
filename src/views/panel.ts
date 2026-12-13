// The panel: an ordinary window with the same ring. Drop files on it (or choose them) and click a segment.
// This is the way to use Formora on Linux, where a global drag hook is not possible, and a fallback on Windows.
import { api, on, type Lists } from '../api';
import { boot, init, titlebar, toast } from '../common';
import { h, svg } from '../dom';
import { icons } from '../icons';
import { t } from '../i18n';
import { caption, centerOf, segments, startMode, type Mode } from '../model';
import { createRing } from '../ring';

const S = 500;

export async function mountPanel(): Promise<void> {
  await boot();
  const root = document.getElementById('app')!;
  document.title = 'Formora';
  let lists: Lists | null = null;
  let mode: Mode = 'convert';

  const settingsBtn = h('button', { class: 'tb-btn', title: t('tray.settings'), 'aria-label': t('tray.settings'), onclick: () => void api.openSettings() }, svg(icons.settings));
  const body = h('main', { class: 'panel-body' });
  root.append(titlebar({ title: 'Formora', actions: [settingsBtn], maximize: false }), body);

  const render = () => {
    body.replaceChildren();
    if (!lists || !lists.files.length) {
      const zone = h(
        'div',
        { class: 'dropzone', id: 'dropzone' },
        h('span', { class: 'dz-ico' }, svg(icons.download, 'ico big')),
        h('div', { class: 'dz-title' }, t('panel.drop')),
        h('div', { class: 'hint' }, t('panel.dropHint')),
        h('button', { class: 'btn primary', onclick: () => void choose() }, svg(icons.folder), t('panel.choose')),
      );
      body.append(zone);
      if (init.platform === 'windows') body.append(h('p', { class: 'hint panel-tip' }, t('panel.tipWin', { key: triggerName() })));
      else body.append(h('p', { class: 'hint panel-tip' }, t('panel.tipLinux')));
      return;
    }
    const l = lists;
    const names = l.files.slice(0, 4).map((f) => h('span', { class: 'chip', title: f.path }, f.name));
    if (l.files.length > 4) names.push(h('span', { class: 'chip more' }, `+${l.files.length - 4}`));
    const modeBar = h(
      'div',
      { class: 'segmented mode-bar' },
      ...(['convert', 'edit'] as Mode[]).map((m) =>
        h('button', { class: `seg${m === mode ? ' active' : ''}`, onclick: () => { mode = m; render(); } }, t(`mode.${m}`)),
      ),
    );
    const cx = S / 2;
    const cy = 262;
    const ring = createRing(S, 520, cx, cy);
    const segs = segments(mode, l);
    ring.set(segs, centerOf(mode));
    const cap = h('div', { class: 'panel-caption' }, caption(mode, l, null));
    ring.el.addEventListener('pointermove', (e) => {
      const r = ring.el.getBoundingClientRect();
      const k = S / r.width;
      const id = ring.hit((e.clientX - r.left) * k - cx, (e.clientY - r.top) * k - cy);
      ring.setActive(id);
      cap.textContent = caption(mode, l, id);
    });
    ring.el.addEventListener('pointerleave', () => { ring.setActive(null); cap.textContent = caption(mode, l, null); });
    ring.el.addEventListener('click', (e) => {
      const r = ring.el.getBoundingClientRect();
      const k = S / r.width;
      const id = ring.hit((e.clientX - r.left) * k - cx, (e.clientY - r.top) * k - cy);
      if (!id) return;
      if (id === 'center') {
        const other: Mode = mode === 'convert' ? 'edit' : 'convert';
        if ((other === 'convert' ? l.targets : l.edits).length) { mode = other; render(); }
        return;
      }
      void api.runAction(mode, id, l.files.map((f) => f.path));
      toast(mode === 'convert' ? t('panel.queued') : t('panel.opened'));
    });
    body.append(
      h('div', { class: 'panel-files' }, ...names, h('button', { class: 'btn quiet small', onclick: () => { lists = null; render(); } }, svg(icons.close), t('panel.clear'))),
      modeBar,
      cap,
      h('div', { class: 'panel-ring' }, ring.el),
    );
  };

  async function choose() {
    const files = await api.pickFiles();
    if (files.length) setFiles(await api.lists(files));
  }

  function setFiles(l: Lists) {
    lists = l;
    mode = startMode(l);
    render();
  }

  await on<boolean>('panel:hover', (v) => document.getElementById('dropzone')?.classList.toggle('hot', v));
  await on<Lists>('panel:files', setFiles);
  render();
}

function triggerName(): string {
  const k = init.config.trigger;
  return k === 'ctrl+shift' ? 'Ctrl+Shift' : k.charAt(0).toUpperCase() + k.slice(1);
}
