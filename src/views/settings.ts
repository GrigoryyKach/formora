// Settings window. Changes are saved as they are made.
import { api, isNewer, on, type Config, type Download, type FfmpegStatus, type UpdatePhase } from '../api';
import { boot, debounce, fmtBytes, init, seg, slider, switchEl, titlebar } from '../common';
import { h, svg } from '../dom';
import { icons } from '../icons';
import { LANGS, t, type Lang } from '../i18n';

export async function mountSettings(): Promise<void> {
  await boot();
  const root = document.getElementById('app')!;
  document.title = 'Formora';
  const cfg: Config = structuredClone(init.config);
  const save = debounce(() => void api.saveConfig(cfg).then((c) => Object.assign(cfg, c)), 250);
  const change = (fn: () => void) => { fn(); save(); };

  const main = h('main', { class: 'settings-body' });
  root.append(titlebar({ title: `Formora · ${t('set.title')}`, minimize: true }), main);

  const row = (title: string, hint: string | null, control: HTMLElement | null, cls = '') =>
    h('div', { class: `set-row ${cls}` }, h('div', { class: 'set-text' }, h('div', { class: 'set-title' }, title), hint ? h('div', { class: 'hint' }, hint) : null), control);
  const card = (...rows: (HTMLElement | null)[]) => h('div', { class: 'set-card' }, ...rows.filter(Boolean) as HTMLElement[]);
  const section = (title: string) => h('div', { class: 'section-title' }, title);
  const rangeRow = (title: string, min: number, max: number, value: number, unit: string, set: (v: number) => void, hint: string | null = null) => {
    const val = h('span', { class: 'range-val num' }, `${value}${unit}`);
    const s = slider(min, max, value, (v) => { val.textContent = `${v}${unit}`; set(v); save(); });
    return row(title, hint, h('div', { class: 'range-box' }, s.el, val));
  };

  // ───── General ─────
  const trig = (['ctrl', 'alt', 'shift', 'ctrl+shift'] as const).map((v) => ({ v, label: v === 'ctrl+shift' ? 'Ctrl+Shift' : v[0].toUpperCase() + v.slice(1) }));
  const exclHost = h('div', { class: 'chips' });
  const drawExcl = () => {
    exclHost.replaceChildren(
      ...cfg.excluded.map((p) => h('span', { class: 'chip removable' }, p, h('button', { class: 'chip-x', 'aria-label': t('win.close'), onclick: () => change(() => { cfg.excluded = cfg.excluded.filter((x) => x !== p); drawExclAll(); }) }, svg(icons.close)))),
    );
  };
  const exclRow = h('div', { class: 'set-row' }, exclHost);
  const drawExclAll = () => { drawExcl(); exclRow.hidden = cfg.excluded.length === 0; };
  drawExclAll();
  const exclInput = h('input', { class: 'input', placeholder: init.platform === 'windows' ? 'photoshop.exe' : 'gimp', 'aria-label': t('set.excluded') }) as HTMLInputElement;
  const addExcl = () => {
    const v = exclInput.value.trim().toLowerCase();
    if (v && !cfg.excluded.includes(v)) change(() => { cfg.excluded.push(v); drawExclAll(); });
    exclInput.value = '';
  };
  exclInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') addExcl(); });

  main.append(
    section(t('set.general')),
    card(
      row(t('set.language'), null, seg<Lang>((cfg.language ?? 'en') as Lang, LANGS.map((l) => ({ v: l.code, label: l.name })), (v) => change(() => (cfg.language = v)))),
      row(t('set.theme'), null, seg(cfg.theme, [{ v: 'system', label: t('set.theme.system') }, { v: 'light', label: t('set.theme.light') }, { v: 'dark', label: t('set.theme.dark') }], (v) => change(() => (cfg.theme = v)))),
      row(t('set.autostart'), t('set.autostart.hint'), switchEl(cfg.autostart, (v) => change(() => (cfg.autostart = v)), t('set.autostart'))),
      init.platform === 'windows'
        ? row(t('set.trigger'), t('set.trigger.hint'), seg(cfg.trigger, trig, (v) => change(() => (cfg.trigger = v))))
        : row(t('set.trigger'), t('set.linuxNoHook'), null),
      init.platform === 'windows'
        ? row(t('set.excluded'), t('set.excluded.hint'), h('div', { class: 'excl-add' }, exclInput, h('button', { class: 'btn small', onclick: addExcl }, svg(icons.plus), t('set.add'))), 'col')
        : null,
      init.platform === 'windows' ? exclRow : null,
      init.platform === 'windows' ? row(t('set.fullscreen'), t('set.fullscreen.hint'), switchEl(cfg.overFullscreen, (v) => change(() => (cfg.overFullscreen = v)), t('set.fullscreen'))) : null,
      init.platform === 'windows' ? row(t('set.prewarm'), t('set.prewarm.hint'), switchEl(cfg.menuPrewarm, (v) => change(() => (cfg.menuPrewarm = v)), t('set.prewarm'))) : null,
    ),
  );

  // ───── Quality ─────
  main.append(
    section(t('set.quality')),
    card(
      rangeRow('JPG', 40, 100, cfg.jpgQuality, '', (v) => (cfg.jpgQuality = v)),
      rangeRow('WEBP', 40, 100, cfg.webpQuality, '', (v) => (cfg.webpQuality = v)),
      row('MP3', null, seg(cfg.mp3Kbps, [128, 192, 256, 320].map((v) => ({ v, label: `${v}k` })), (v) => change(() => (cfg.mp3Kbps = v)))),
      rangeRow('H.264 CRF', 14, 32, cfg.h264Crf, '', (v) => (cfg.h264Crf = v), t('set.crf.hint')),
    ),
    section(t('set.jobs')),
    card(row(t('set.concurrency'), t('set.concurrency.hint'), seg(cfg.concurrency, [1, 2, 3, 4].map((v) => ({ v, label: String(v) })), (v) => change(() => (cfg.concurrency = v))))),
  );

  // ───── FFmpeg ─────
  const ffState = h('div', { class: 'hint' });
  const ffBar = h('div', { class: 'bar', hidden: true }, h('div', { class: 'bar-fill' }));
  const ffPath = h('input', { class: 'input', value: cfg.ffmpegPath, placeholder: t('set.ffmpeg.pathPh'), 'aria-label': t('set.ffmpeg.path') }) as HTMLInputElement;
  const showFf = (s: FfmpegStatus) => {
    ffState.textContent = s.found ? t('set.ffmpeg.found', { v: s.version.replace(/^ffmpeg version\s*/, '').split(' ')[0] }) : t('set.ffmpeg.missing', { mb: s.downloadMb });
    ffState.className = `hint ${s.found ? 'ok' : 'warn'}`;
    dlBtn.disabled = s.found;
  };
  const dlBtn = h('button', { class: 'btn small', onclick: () => { void api.ffmpegDownload(); ffBar.hidden = false; } }, svg(icons.download), t('set.ffmpeg.download')) as HTMLButtonElement;
  ffPath.addEventListener('change', () => change(() => { cfg.ffmpegPath = ffPath.value.trim(); }));
  const checkBtn = h('button', { class: 'btn small', onclick: async () => { cfg.ffmpegPath = ffPath.value.trim(); await api.saveConfig(cfg); showFf(await api.ffmpegCheck(null)); } }, svg(icons.refresh), t('set.ffmpeg.check'));
  const browse = h('button', { class: 'btn small', onclick: async () => { const p = await api.pickFfmpeg(); if (p) { ffPath.value = p; cfg.ffmpegPath = p; await api.saveConfig(cfg); showFf(await api.ffmpegCheck(null)); } } }, svg(icons.folder), t('set.browse'));
  showFf(init.ffmpeg);
  void on<Download>('ffmpeg:download', (d) => {
    ffBar.hidden = d.phase === 'idle' || d.phase === 'done';
    (ffBar.firstElementChild as HTMLElement).style.transform = `scaleX(${d.total ? Math.min(1, d.done / d.total) : 0})`;
    if (d.phase === 'downloading') ffState.textContent = `${t('dl.downloading')} ${fmtBytes(d.done)} / ${fmtBytes(d.total)}`;
    if (d.phase === 'verifying') ffState.textContent = t('dl.verifying');
    if (d.phase === 'extracting') ffState.textContent = t('dl.extracting');
    if (d.phase === 'failed') ffState.textContent = `${t('dl.failed')}: ${d.error ?? ''}`;
    if (d.phase === 'done') void api.ffmpegInfo().then(showFf);
  });
  main.append(
    section('FFmpeg'),
    card(
      row(t('set.ffmpeg.title'), null, null, 'col'),
      h('div', { class: 'set-row col' }, ffState, ffBar),
      h('div', { class: 'set-row' }, h('div', { class: 'path-row' }, ffPath, browse)),
      h('div', { class: 'set-row' }, h('div', { class: 'btn-row' }, checkBtn, dlBtn)),
    ),
  );

  // ───── Support ─────
  main.append(
    h('div', { class: 'section-title' }, t('support.title')),
    h(
      'div',
      { class: 'set-card' },
      h(
        'div',
        { class: 'set-row support-row' },
        h(
          'div',
          { class: 'set-text' },
          h('div', { class: 'hint' }, t('support.text')),
          h('button', { class: 'btn small support-btn', onclick: () => void api.openUrl(init.supportUrl) }, svg(icons.external), t('support.button')),
        ),
        h('figure', { class: 'support-qr' }, h('img', { src: './support-qr.png', width: 128, height: 128, alt: init.supportUrl }), h('figcaption', null, t('support.scan'))),
      ),
    ),
  );

  // ───── About ─────
  const upd = h('div', { class: 'hint' }, t('upd.installed', { v: init.version }));
  const updBtn = h('button', { class: 'btn small', onclick: () => void check() }, svg(icons.refresh), t('upd.check')) as HTMLButtonElement;
  const applyBtn = h('button', { class: 'btn small primary', hidden: true, onclick: () => void apply() }, svg(icons.download), t('upd.update')) as HTMLButtonElement;
  let latest = '';
  async function check() {
    upd.textContent = t('upd.checking');
    const r = await api.checkUpdate();
    if (!r) upd.textContent = t('upd.failed');
    else if (isNewer(r.tag, init.version)) { latest = r.tag; upd.textContent = t('upd.available', { v: r.tag.replace(/^v/, '') }); applyBtn.hidden = false; }
    else upd.textContent = t('upd.latest', { v: init.version });
  }
  async function apply() {
    const route = await api.applyUpdate();
    if (route === 'launcher') { await api.exit(); return; }
    if (route === 'self') {
      applyBtn.disabled = true;
      const poll = async () => {
        const p: UpdatePhase = await api.updatePhase();
        if (p.phase === 'failed') { upd.textContent = t('upd.err'); applyBtn.disabled = false; return; }
        if (p.phase === 'downloading') upd.textContent = `${t('dl.downloading')} ${fmtBytes(p.done)}${p.total ? ' / ' + fmtBytes(p.total) : ''}`;
        else upd.textContent = t(`upd.${p.phase}` as 'upd.installing');
        setTimeout(poll, 400);
      };
      void poll();
    }
  }
  void latest;
  const link = (text: string, url: string) => h('button', { class: 'btn link', onclick: () => void api.openUrl(url) }, text);
  main.append(
    section(t('set.about')),
    card(
      row(`Formora ${init.version}`, null, h('div', { class: 'btn-row' }, updBtn, applyBtn)),
      h('div', { class: 'set-row col' }, upd, h('label', { class: 'check-row' }, switchEl(cfg.checkUpdates, (v) => change(() => (cfg.checkUpdates = v)), t('set.checkUpdates')), h('span', null, t('set.checkUpdates')))),
      h(
        'div',
        { class: 'set-row col licenses' },
        h('div', { class: 'hint' }, t('about.mit')),
        h('div', { class: 'hint' }, t('about.ffmpeg', { tag: init.buildTag })),
        h('div', { class: 'link-row' }, link('ffmpeg.org', 'https://ffmpeg.org/'), link('BtbN/FFmpeg-Builds', 'https://github.com/BtbN/FFmpeg-Builds'), link('Lucide (ISC)', 'https://lucide.dev/'), link('GitHub', `https://github.com/${init.repo}`)),
        h('div', { class: 'hint' }, `${t('about.data')}: ${init.dataDir}`),
      ),
    ),
  );
  if (init.update) void check();
}
