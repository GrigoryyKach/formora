// The small window in the corner: running and waiting jobs with percent and Cancel, then the recent results
// with "Show in folder" and, for a failure, the last lines of FFmpeg's error. It exists only while there is
// something to show and closes itself a few seconds after everything went well.
import { api, on, type JobView } from '../api';
import { boot, titlebar } from '../common';
import { h, svg } from '../dom';
import { icons } from '../icons';
import { t } from '../i18n';

export async function mountProgress(): Promise<void> {
  await boot();
  const root = document.getElementById('app')!;
  const list = h('main', { class: 'prog-list' });
  root.append(titlebar({ title: t('prog.title'), minimize: false }), list);
  const open = new Set<number>();
  let closeTimer = 0;

  const row = (j: JobView) => {
    const active = j.state === 'running' || j.state === 'queued';
    const head = h(
      'div',
      { class: 'prog-head' },
      h('span', { class: 'prog-name', title: j.name }, j.name),
      h('span', { class: 'tag' }, j.label),
      active ? h('button', { class: 'icon-btn small', title: t('prog.cancel'), 'aria-label': t('prog.cancel'), onclick: () => void api.cancelJob(j.id) }, svg(icons.close)) : null,
    );
    let body: HTMLElement;
    if (active) {
      body = h('div', { class: 'prog-line' }, h('div', { class: 'bar' }, h('div', { class: 'bar-fill', style: `transform:scaleX(${j.percent / 100})` })), h('span', { class: 'num prog-pc' }, j.state === 'queued' ? t('prog.waiting') : `${j.percent}%`));
    } else if (j.state === 'done') {
      body = h('div', { class: 'prog-line' }, h('span', { class: 'ok-ico' }, svg(icons.check)), h('span', { class: 'prog-msg' }, t('prog.done')), h('button', { class: 'btn link', onclick: () => void api.reveal(j.out ?? '') }, t('prog.show')));
    } else if (j.state === 'cancelled') {
      body = h('div', { class: 'prog-line hint' }, t('prog.cancelled'));
    } else {
      body = h(
        'div',
        { class: 'prog-fail' },
        h('div', { class: 'prog-line' }, h('span', { class: 'bad-ico' }, svg(icons.alert)), h('span', { class: 'prog-msg bad' }, j.error ?? t('prog.failed')), j.details ? h('button', { class: 'btn link', onclick: () => { open.has(j.id) ? open.delete(j.id) : open.add(j.id); void refresh(); } }, t('prog.details')) : null),
        open.has(j.id) && j.details ? h('pre', { class: 'details' }, j.details) : null,
      );
    }
    return h('div', { class: 'prog-row' }, head, body);
  };

  const draw = (jobs: JobView[]) => {
    list.replaceChildren(...jobs.map(row));
    if (!jobs.length) list.append(h('div', { class: 'hint prog-empty' }, t('prog.empty')));
    const busy = jobs.some((j) => j.state === 'running' || j.state === 'queued');
    const failed = jobs.slice(0, 3).some((j) => j.state === 'failed') || open.size > 0;
    clearTimeout(closeTimer);
    if (!busy && !failed && jobs.length) closeTimer = window.setTimeout(() => void api.closeWindow('progress'), 5000);
  };

  async function refresh() {
    draw(await api.queue());
  }
  await on<JobView[]>('queue:update', draw);
  await refresh();
}
