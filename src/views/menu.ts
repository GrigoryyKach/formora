// The drag menu: a ring around the pointer. The window is the drop target; Rust sends the files that are dragged
// over it and the pointer position, this page draws the ring and says which segment a drop landed on.
import { api, on, type Lists, type MenuInit } from '../api';
import { applyTheme } from '../common';
import { setLang } from '../i18n';
import { centerOf, caption, segments, startMode, type Mode } from '../model';
import { createRing, outerRadius, type RingView } from '../ring';

const W = 560;
const H = 620;
const DWELL_MS = 400;

export async function mountMenu(): Promise<void> {
  document.body.classList.add('menu-page');
  const root = document.getElementById('app')!;
  const stage = document.createElement('div');
  stage.className = 'menu-stage';
  const cap = document.createElement('div');
  cap.className = 'menu-caption';
  root.append(stage);
  stage.append(cap);

  let ring: RingView;
  let lists: Lists = { files: [], kind: null, targets: [], edits: [] };
  let mode: Mode = 'convert';
  let active: string | null = null;
  let dwell = 0;
  // The menu opens with the pointer on the centre: the dwell only counts after the pointer has left it once.
  let armed = false;
  let cx = W / 2;
  let cy = H / 2;

  const paint = () => {
    ring.set(segments(mode, lists), centerOf(mode));
    ring.setActive(active);
    const top = cy - outerRadius(segments(mode, lists)) - 34;
    cap.style.top = `${Math.max(4, top)}px`;
    cap.style.left = `${cx}px`;
    cap.textContent = caption(mode, lists, active);
  };

  const setActive = (id: string | null) => {
    if (id === active) return;
    active = id;
    ring.setActive(id);
    cap.textContent = caption(mode, lists, id);
    clearTimeout(dwell);
    // Clicking is impossible while dragging, so resting on the centre switches the mode.
    if (id !== 'center') armed = true;
    else if (armed) dwell = window.setTimeout(toggle, DWELL_MS);
  };

  const toggle = () => {
    const other: Mode = mode === 'convert' ? 'edit' : 'convert';
    const has = other === 'convert' ? lists.targets.length : lists.edits.length;
    if (!has) return;
    mode = other;
    active = 'center';
    paint();
  };

  const apply = (i: MenuInit) => {
    setLang(i.lang);
    applyTheme(i.theme);
    lists = i.lists;
    mode = startMode(lists);
    cx = i.cx;
    cy = i.cy;
    active = null;
    armed = false;
    stage.style.setProperty('--cx', `${cx}px`);
    stage.style.setProperty('--cy', `${cy}px`);
    ring.el.style.left = `${cx - W / 2}px`;
    ring.el.style.top = `${cy - H / 2}px`;
    paint();
    stage.classList.remove('in');
    void stage.offsetWidth;
    stage.classList.add('in');
    // Two frames later the ring is on screen: tell Rust (it only measures the time in test builds).
    requestAnimationFrame(() => requestAnimationFrame(() => void api.menuPainted()));
  };

  // Ring drawn in a W x H box whose centre is the ring centre; the box is moved so the centre lands on the pointer.
  ring = createRing(W, H, W / 2, H / 2);
  stage.append(ring.el);

  const at = (p: { x: number; y: number }) => {
    const dpr = window.devicePixelRatio || 1;
    return ring.hit(p.x / dpr - cx, p.y / dpr - cy);
  };

  await on('menu:files', (l: Lists) => {
    lists = l;
    mode = startMode(l);
    paint();
  });
  await on('menu:over', (p: { x: number; y: number }) => setActive(at(p)));
  await on('menu:leave', () => setActive(null));
  await on('menu:mode', () => toggle());
  await on('menu:drop', (p: { x: number; y: number }) => {
    clearTimeout(dwell);
    const id = at(p) ?? active;
    if (!id || id === 'center' || !lists.files.length) {
      void api.menuClose();
      return;
    }
    void api.runAction(mode, id, lists.files.map((f) => f.path));
  });
  await on('menu:reset', (i: MenuInit) => apply(i));
  await on('menu:hidden', () => {
    clearTimeout(dwell);
    stage.classList.remove('in');
  });

  // A real click only happens when nothing is being dragged (a test run, or a drag that ended early).
  stage.addEventListener('pointerdown', (e) => {
    const g = (e.target as Element).closest('.seg-g');
    const id = g?.getAttribute('data-id');
    if (!id) {
      void api.menuClose();
    } else if (id === 'center') {
      toggle();
    } else if (lists.files.length) {
      void api.runAction(mode, id, lists.files.map((f) => f.path));
    }
  });
  stage.addEventListener('pointerleave', () => setActive(null));
  stage.addEventListener('pointermove', (e) => {
    setActive(ring.hit(e.clientX - cx, e.clientY - cy));
  });

  apply(await api.menuReady());
  document.documentElement.setAttribute('data-ready', '1');
}
