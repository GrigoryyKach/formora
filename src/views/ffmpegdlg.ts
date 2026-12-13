// "FFmpeg is needed for video and audio (about N MB). Download?" Shown the first time something needs it.
import { api, on, type Download } from '../api';
import { boot, fmtBytes, init, titlebar } from '../common';
import { h, svg } from '../dom';
import { icons } from '../icons';
import { t } from '../i18n';

export async function mountFfmpegDialog(): Promise<void> {
  await boot();
  const root = document.getElementById('app')!;
  const body = h('main', { class: 'dlg-body' });
  root.append(titlebar({ title: 'FFmpeg', minimize: false }), body);
  const mb = init.ffmpeg.downloadMb;

  const ask = () => {
    body.replaceChildren(
      h('div', { class: 'dlg-title' }, t('dlg.ffmpeg.title')),
      h('p', { class: 'hint' }, t('dlg.ffmpeg.text', { mb })),
      h('p', { class: 'hint' }, t('dlg.ffmpeg.note')),
      h('div', { class: 'modal-actions' }, h('button', { class: 'btn', onclick: () => void api.closeWindow('ffmpeg') }, t('dlg.cancel')), h('button', { class: 'btn primary', onclick: () => void api.ffmpegDownload() }, svg(icons.download), t('dlg.download'))),
    );
  };
  const working = (d: Download) => {
    const text = d.phase === 'downloading' ? `${t('dl.downloading')} ${fmtBytes(d.done)} / ${fmtBytes(d.total)}` : d.phase === 'verifying' ? t('dl.verifying') : t('dl.extracting');
    body.replaceChildren(
      h('div', { class: 'dlg-title' }, t('dlg.ffmpeg.title')),
      h('div', { class: 'hint' }, text),
      h('div', { class: 'bar' }, h('div', { class: 'bar-fill', style: `transform:scaleX(${d.total ? Math.min(1, d.done / d.total) : 0})` })),
    );
  };
  const failed = (d: Download) => {
    body.replaceChildren(
      h('div', { class: 'dlg-title' }, t('dl.failed')),
      h('p', { class: 'hint bad' }, d.error ?? ''),
      h('div', { class: 'modal-actions' }, h('button', { class: 'btn', onclick: () => void api.closeWindow('ffmpeg') }, t('dlg.cancel')), h('button', { class: 'btn primary', onclick: () => void api.ffmpegDownload() }, t('dlg.retry'))),
    );
  };
  const show = (d: Download) => {
    if (d.phase === 'done') { void api.closeWindow('ffmpeg'); return; }
    if (d.phase === 'failed') failed(d);
    else if (d.phase === 'idle') ask();
    else working(d);
  };
  await on<Download>('ffmpeg:download', show);
  show(await api.ffmpegDownloadState());
}
