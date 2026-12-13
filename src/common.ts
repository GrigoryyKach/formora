// Shared bits of every window: theme and language, the title bar, formatting helpers.
import { getCurrentWindow } from '@tauri-apps/api/window';
import { api, on, type Config, type InitData } from './api';
import { h, svg } from './dom';
import { icons, logo } from './icons';
import { setLang, t, type Lang } from './i18n';

export let init: InitData;

export function applyTheme(theme: string): void {
  const root = document.documentElement;
  if (theme === 'light' || theme === 'dark') root.setAttribute('data-theme', theme);
  else root.removeAttribute('data-theme');
}

/** Reads the settings, applies theme and language. Every window calls this first. */
export async function boot(reloadOnLanguage = true): Promise<InitData> {
  init = await api.init();
  setLang(init.language as Lang);
  applyTheme(init.config.theme);
  document.documentElement.lang = init.language;
  void on<Config>('config:changed', (c) => {
    const changed = c.language !== init.language;
    init.config = c;
    applyTheme(c.theme);
    // The page is drawn once; a new language needs a new page (not for editors, which hold unsaved work).
    if (changed && reloadOnLanguage) location.reload();
  });
  return init;
}

export function winLabel(): string {
  return getCurrentWindow().label;
}

export interface TitleOpts {
  title: string;
  /** Extra controls placed before the window buttons. */
  actions?: HTMLElement[];
  /** Called instead of closing when set; return false to keep the window. */
  onClose?: () => void;
  minimize?: boolean;
  maximize?: boolean;
}

/** Title bar with a drag area and window buttons (the windows have no native frame). */
export function titlebar(o: TitleOpts): HTMLElement {
  const win = getCurrentWindow();
  const btn = (icon: keyof typeof icons, label: string, fn: () => void, cls = '') => {
    const b = h('button', { class: `tb-btn ${cls}`, title: label, 'aria-label': label, onclick: fn }, svg(icons[icon]));
    return b;
  };
  const nodes: HTMLElement[] = [...(o.actions ?? [])];
  if (o.minimize !== false) nodes.push(btn('minimize', t('win.minimize'), () => void win.minimize()));
  if (o.maximize) nodes.push(btn('maximize', t('win.maximize'), () => void win.toggleMaximize()));
  nodes.push(btn('close', t('win.close'), () => (o.onClose ? o.onClose() : void api.closeWindow(win.label)), 'close'));
  return h(
    'header',
    { class: 'titlebar', 'data-tauri-drag-region': true },
    h('div', { class: 'brand', 'data-tauri-drag-region': true }, h('span', { class: 'brand-logo', html: logo }), h('span', { class: 'brand-name', 'data-tauri-drag-region': true }, o.title)),
    h('div', { class: 'spacer', 'data-tauri-drag-region': true }),
    ...nodes,
  );
}

// ───────────── formatting ─────────────

export function fmtTime(sec: number, ms = true): string {
  const neg = sec < 0;
  const s = Math.abs(sec);
  const total = Math.round(s * 1000);
  const hh = Math.floor(total / 3600000);
  const mm = Math.floor((total % 3600000) / 60000);
  const ss = Math.floor((total % 60000) / 1000);
  const mmm = total % 1000;
  const p2 = (n: number) => String(n).padStart(2, '0');
  return `${neg ? '-' : ''}${p2(hh)}:${p2(mm)}:${p2(ss)}${ms ? '.' + String(mmm).padStart(3, '0') : ''}`;
}

/** `HH:MM:SS.mmm`, `MM:SS.mmm`, `SS.mmm` or plain seconds; `null` when it is not a time. */
export function parseTime(text: string): number | null {
  const s = text.trim().replace(',', '.');
  if (!s) return null;
  const parts = s.split(':');
  if (parts.length > 3 || parts.some((p) => p === '' || !/^\d+(\.\d+)?$/.test(p))) return null;
  let sec = 0;
  for (const p of parts) sec = sec * 60 + parseFloat(p);
  return sec;
}

export function fmtBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1048576) return `${(n / 1024).toFixed(0)} KB`;
  if (n < 1073741824) return `${(n / 1048576).toFixed(n < 10485760 ? 2 : 1)} MB`;
  return `${(n / 1073741824).toFixed(2)} GB`;
}

export function clamp(v: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, v));
}

export function debounce<A extends unknown[]>(fn: (...a: A) => void, ms: number): (...a: A) => void {
  let id = 0;
  return (...a: A) => {
    clearTimeout(id);
    id = window.setTimeout(() => fn(...a), ms);
  };
}

// ───────────── small controls ─────────────

export function switchEl(on: boolean, onchange: (v: boolean) => void, label: string): HTMLElement {
  const input = h('input', { type: 'checkbox', 'aria-label': label }) as HTMLInputElement;
  input.checked = on;
  input.addEventListener('change', () => onchange(input.checked));
  return h('span', { class: 'switch' }, input, h('span'));
}

export function seg<T extends string | number>(value: T, options: { v: T; label: string }[], onpick: (v: T) => void): HTMLElement {
  const root = h('div', { class: 'segmented', role: 'group' });
  const draw = (cur: T) => {
    root.replaceChildren(
      ...options.map((o) =>
        h('button', { class: `seg${o.v === cur ? ' active' : ''}`, 'aria-pressed': o.v === cur, onclick: () => { draw(o.v); onpick(o.v); } }, o.label),
      ),
    );
  };
  draw(value);
  return root;
}

export function slider(min: number, max: number, value: number, onchange: (v: number) => void, oncommit?: (v: number) => void, step = 1): { el: HTMLInputElement } {
  const el = h('input', { type: 'range', class: 'range', min, max, step, value }) as HTMLInputElement;
  el.addEventListener('input', () => onchange(Number(el.value)));
  el.addEventListener('change', () => oncommit?.(Number(el.value)));
  return { el };
}

export function toast(text: string, ms = 3200): void {
  let host = document.querySelector('.toast-host');
  if (!host) {
    host = h('div', { class: 'toast-host' });
    document.body.append(host);
  }
  const el = h('div', { class: 'toast' }, text);
  host.append(el);
  setTimeout(() => el.remove(), ms);
}

/** In-page confirmation (the native `confirm` is not styled and blocks the window). */
export function confirmDialog(text: string, yes: string, no: string, danger = false): Promise<boolean> {
  return new Promise((resolve) => {
    const done = (v: boolean) => { back.remove(); resolve(v); };
    const back = h(
      'div',
      { class: 'modal-back', onclick: (e: Event) => { if (e.target === back) done(false); } },
      h('div', { class: 'modal', role: 'dialog', 'aria-modal': true },
        h('p', null, text),
        h('div', { class: 'modal-actions' },
          h('button', { class: 'btn', onclick: () => done(false) }, no),
          h('button', { class: `btn ${danger ? 'danger' : 'primary'}`, onclick: () => done(true), id: 'modal-yes' }, yes))),
    );
    document.body.append(back);
    (back.querySelector('#modal-yes') as HTMLElement).focus();
    back.addEventListener('keydown', (e) => { if (e.key === 'Escape') { e.stopPropagation(); done(false); } });
  });
}
