// The ring ("doughnut") of segments around the pointer: geometry, drawing as SVG, hit testing.
// Used by the drag menu (the pointer position comes from Rust, there are no DOM events during a drag)
// and by the panel (real clicks).
import { icons, type IconName } from './icons';

export interface Seg {
  id: string;
  label: string;
  icon?: IconName;
}

interface Placed extends Seg {
  ring: 1 | 2;
  a0: number;
  a1: number;
}

/** Radii in logical pixels. The first ring is ~320 px across, as asked. */
export const R = { center: 56, r1in: 80, r1out: 160, r2in: 166, r2out: 234, gap: 2 };
const TAU = Math.PI * 2;

export const INNER_MAX = 10;

/** Up to ten segments on the inner ring; from the eleventh on, outer segments of the same width, centred at the bottom. */
export function place(segs: Seg[]): Placed[] {
  const first = segs.slice(0, INNER_MAX);
  const second = segs.slice(INNER_MAX);
  const out: Placed[] = [];
  const n = first.length;
  if (!n) return out;
  // One segment would be a full circle, which an arc cannot draw: leave a small opening at the top.
  const span = n === 1 ? TAU - 0.2 : TAU / n;
  const start = n === 1 ? 0.1 : 0;
  first.forEach((s, i) => out.push({ ...s, ring: 1, a0: start + i * span, a1: start + (i + 1) * span }));
  const begin = Math.PI - (second.length * span) / 2;
  second.forEach((s, i) => out.push({ ...s, ring: 2, a0: begin + i * span, a1: begin + (i + 1) * span }));
  return out;
}

export function outerRadius(segs: Seg[]): number {
  return segs.length > INNER_MAX ? R.r2out : R.r1out;
}

const pt = (cx: number, cy: number, r: number, a: number): [number, number] => [cx + r * Math.sin(a), cy - r * Math.cos(a)];
const f = (n: number) => n.toFixed(2);

function sector(cx: number, cy: number, rin: number, rout: number, a0: number, a1: number): string {
  const po = R.gap / rout;
  const pi = R.gap / rin;
  const [x0, y0] = pt(cx, cy, rout, a0 + po);
  const [x1, y1] = pt(cx, cy, rout, a1 - po);
  const [x2, y2] = pt(cx, cy, rin, a1 - pi);
  const [x3, y3] = pt(cx, cy, rin, a0 + pi);
  const large = a1 - a0 > Math.PI ? 1 : 0;
  return `M${f(x0)} ${f(y0)}A${rout} ${rout} 0 ${large} 1 ${f(x1)} ${f(y1)}L${f(x2)} ${f(y2)}A${rin} ${rin} 0 ${large} 0 ${f(x3)} ${f(y3)}Z`;
}

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

/** Splits a label into at most two lines at a space near the middle. */
function lines(label: string, max: number): string[] {
  if (label.length <= max || !label.includes(' ')) return [label];
  const words = label.split(' ');
  let best = 1;
  let diff = Infinity;
  for (let i = 1; i < words.length; i++) {
    const d = Math.abs(words.slice(0, i).join(' ').length - words.slice(i).join(' ').length);
    if (d < diff) { diff = d; best = i; }
  }
  return [words.slice(0, best).join(' '), words.slice(best).join(' ')];
}

function iconAt(name: IconName, x: number, y: number, size = 20): string {
  return icons[name].replace('<svg ', `<svg x="${f(x - size / 2)}" y="${f(y - size / 2)}" `);
}

export interface RingView {
  el: SVGSVGElement;
  /** Replaces the segments and the centre. */
  set(segs: Seg[], center: { icon: IconName; label: string }): void;
  setActive(id: string | null): void;
  /** Segment (or `center`) under a point given relative to the ring centre, or null. */
  hit(dx: number, dy: number): string | null;
  outer(): number;
}

/** Ring drawn into an SVG of `w` x `h` logical pixels with its centre at (cx, cy). */
export function createRing(w: number, h: number, cx: number, cy: number): RingView {
  const NS = 'http://www.w3.org/2000/svg';
  const el = document.createElementNS(NS, 'svg') as SVGSVGElement;
  el.setAttribute('viewBox', `0 0 ${w} ${h}`);
  el.setAttribute('width', String(w));
  el.setAttribute('height', String(h));
  el.classList.add('ring');
  let placed: Placed[] = [];
  let current: string | null = null;

  const view: RingView = {
    el,
    set(segs, center) {
      placed = place(segs);
      let html = '';
      for (const p of placed) {
        const rin = p.ring === 1 ? R.r1in : R.r2in;
        const rout = p.ring === 1 ? R.r1out : R.r2out;
        const am = (p.a0 + p.a1) / 2;
        const [tx, ty] = pt(cx, cy, (rin + rout) / 2, am);
        let content: string;
        if (p.icon) {
          const ls = lines(p.label, 11);
          const top = ty - 6 - (ls.length - 1) * 6;
          content = iconAt(p.icon, tx, top - 4) + ls.map((l, i) => `<text x="${f(tx)}" y="${f(top + 16 + i * 13)}" class="seg-label">${esc(l)}</text>`).join('');
        } else {
          content = `<text x="${f(tx)}" y="${f(ty)}" class="seg-format">${esc(p.label)}</text>`;
        }
        html += `<g class="seg-g" data-id="${esc(p.id)}"><path class="seg-path" d="${sector(cx, cy, rin, rout, p.a0, p.a1)}"/>${content}</g>`;
      }
      html += `<g class="seg-g center" data-id="center"><circle class="seg-path" cx="${cx}" cy="${cy}" r="${R.center}"/>${iconAt(center.icon, cx, cy - 8, 22)}<text x="${cx}" y="${cy + 24}" class="seg-label">${esc(center.label)}</text></g>`;
      el.innerHTML = html;
      current = null;
    },
    setActive(id) {
      if (id === current) return;
      current = id;
      for (const g of el.querySelectorAll('.seg-g')) g.classList.toggle('on', g.getAttribute('data-id') === id);
    },
    hit(dx, dy) {
      const r = Math.hypot(dx, dy);
      if (r <= R.center + 2) return 'center';
      let a = Math.atan2(dx, -dy);
      if (a < 0) a += TAU;
      for (const p of placed) {
        const rin = p.ring === 1 ? R.r1in : R.r2in;
        const rout = p.ring === 1 ? R.r1out : R.r2out;
        if (r >= rin - 2 && r <= rout + 2 && a >= p.a0 && a < p.a1) return p.id;
      }
      return null;
    },
    outer: () => (placed.some((p) => p.ring === 2) ? R.r2out : R.r1out),
  };
  return view;
}
