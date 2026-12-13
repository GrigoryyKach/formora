import './styles.css';
import { api } from './api';
import { winLabel } from './common';

// One page, several windows: the Rust side opens it as `index.html?w=<view>`.
const view = new URLSearchParams(location.search).get('w') ?? 'panel';
if (view === 'menu') document.documentElement.classList.add('menu-html');

async function start(): Promise<void> {
  switch (view) {
    case 'menu':
      return (await import('./views/menu')).mountMenu();
    case 'panel':
      return (await import('./views/panel')).mountPanel();
    case 'settings':
      return (await import('./views/settings')).mountSettings();
    case 'progress':
      return (await import('./views/progress')).mountProgress();
    case 'ffmpeg':
      return (await import('./views/ffmpegdlg')).mountFfmpegDialog();
    case 'editor': {
      const s = await api.editorInit(winLabel());
      if (s.files.length > 1) return (await import('./views/batch')).mountBatch(s.tool, s.kind);
      if (s.kind === 'image') return (await import('./views/photo')).mountPhoto(s.tool);
      return (await import('./views/video')).mountVideo(s.tool, s.kind === 'audio');
    }
    default:
      document.body.textContent = `Unknown view: ${view}`;
  }
}

start().catch((e) => {
  const pre = document.createElement('pre');
  pre.style.cssText = 'padding:16px;white-space:pre-wrap;user-select:text';
  pre.textContent = String(e instanceof Error ? e.stack : e);
  document.body.append(pre);
});
