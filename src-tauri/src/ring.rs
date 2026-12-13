//! The ring of segments around the pointer: geometry, hit testing and drawing into a bitmap.
//!
//! No window and no platform code is in here, so the picture can be tested anywhere. `ring_win` puts the bitmap on
//! the screen. The drawing follows the page ring of the panel (`src/ring.ts`): same radii, colours of the suite
//! theme, IBM Plex Sans, Lucide icons, a soft shadow.

use ab_glyph::{Font, FontRef, OutlineCurve};
use std::collections::HashMap;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

/// Size of the picture in logical pixels: room for two rings, the caption above them and a shadow.
pub const W: f32 = 560.0;
pub const H: f32 = 620.0;

pub const R_CENTER: f32 = 56.0;
pub const R1_IN: f32 = 80.0;
pub const R1_OUT: f32 = 160.0;
pub const R2_IN: f32 = 166.0;
pub const R2_OUT: f32 = 234.0;
const GAP: f32 = 2.0;
const TAU: f32 = std::f32::consts::TAU;

/// One place on the ring: what it does, how it is called and an icon when the label is not just a format name.
#[derive(Clone, Debug, PartialEq)]
pub struct Seg {
    pub id: String,
    pub label: String,
    pub icon: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub struct Placed {
    pub seg: Seg,
    pub second_ring: bool,
    pub a0: f32,
    pub a1: f32,
}

/// Everything the picture shows.
#[derive(Clone, Debug)]
pub struct Scene {
    pub segs: Vec<Seg>,
    pub center_icon: &'static str,
    pub center_label: String,
    pub caption: String,
    /// Segment id under the pointer, or `center`.
    pub active: Option<String>,
    /// Ring centre in the picture, logical pixels.
    pub cx: f32,
    pub cy: f32,
    pub dark: bool,
}

/// Segments on the inner ring before the outer one starts.
pub const INNER_MAX: usize = 10;

/// Up to ten segments on the inner ring. From the eleventh on, an outer ring is used: its segments are as wide as the
/// inner ones and sit together at the bottom, centred there; the rest of the outer ring stays empty.
pub fn place(segs: &[Seg]) -> Vec<Placed> {
    let mut out = Vec::new();
    let (first, second) = segs.split_at(segs.len().min(INNER_MAX));
    let n = first.len();
    if n == 0 {
        return out;
    }
    // One segment would be a full circle; leave a small opening at the top.
    let span = if n == 1 { TAU - 0.2 } else { TAU / n as f32 };
    let start = if n == 1 { 0.1 } else { 0.0 };
    for (i, s) in first.iter().enumerate() {
        out.push(Placed { seg: s.clone(), second_ring: false, a0: start + i as f32 * span, a1: start + (i + 1) as f32 * span });
    }
    let k = second.len();
    let begin = std::f32::consts::PI - k as f32 * span / 2.0;
    for (i, s) in second.iter().enumerate() {
        out.push(Placed { seg: s.clone(), second_ring: true, a0: begin + i as f32 * span, a1: begin + (i + 1) as f32 * span });
    }
    out
}

pub fn outer_radius(count: usize) -> f32 {
    if count > INNER_MAX { R2_OUT } else { R1_OUT }
}

fn radii(second: bool) -> (f32, f32) {
    if second { (R2_IN, R2_OUT) } else { (R1_IN, R1_OUT) }
}

/// Segment (or `center`) at (dx, dy) from the ring centre, logical pixels.
pub fn hit(segs: &[Seg], dx: f32, dy: f32) -> Option<String> {
    let r = dx.hypot(dy);
    if r <= R_CENTER + 2.0 {
        return Some("center".into());
    }
    let mut a = dx.atan2(-dy);
    if a < 0.0 {
        a += TAU;
    }
    place(segs).into_iter().find_map(|p| {
        let (rin, rout) = radii(p.second_ring);
        (r >= rin - 2.0 && r <= rout + 2.0 && a >= p.a0 && a < p.a1).then(|| p.seg.id.clone())
    })
}

// ───────────────────────────── colours ─────────────────────────────

#[derive(Clone, Copy)]
pub struct Palette {
    pub card: [u8; 4],
    pub raised: [u8; 4],
    pub line: [u8; 4],
    pub text: [u8; 4],
    pub text2: [u8; 4],
    pub accent: [u8; 4],
    pub on_accent: [u8; 4],
}

/// Values of `src/tokens.css` and the Formora accent of `src/styles.css`.
pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            card: [0x19, 0x19, 0x1b, 255],
            raised: [0x23, 0x23, 0x25, 255],
            line: [237, 237, 237, 36],
            text: [0xed, 0xed, 0xed, 255],
            text2: [0xa1, 0xa1, 0xa6, 255],
            accent: [0xee, 0x7f, 0x48, 255],
            on_accent: [0x14, 0x14, 0x15, 255],
        }
    } else {
        Palette {
            card: [255, 255, 255, 255],
            raised: [0xf4, 0xf4, 0xf5, 255],
            line: [23, 23, 23, 36],
            text: [0x17, 0x17, 0x17, 255],
            text2: [0x52, 0x52, 0x52, 255],
            accent: [0xb3, 0x48, 0x12, 255],
            on_accent: [255, 255, 255, 255],
        }
    }
}

fn paint(c: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p.anti_alias = true;
    p
}

fn hex(c: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

// ───────────────────────────── paths ─────────────────────────────

fn pt(cx: f32, cy: f32, r: f32, a: f32) -> (f32, f32) {
    (cx + r * a.sin(), cy - r * a.cos())
}

/// Circular arc from angle `a0` to `a1` (clockwise from the top) as Bezier curves. The path must already be at its start.
fn arc(pb: &mut PathBuilder, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
    let steps = (((a1 - a0).abs() / (std::f32::consts::FRAC_PI_2)).ceil() as usize).max(1);
    let da = (a1 - a0) / steps as f32;
    let k = 4.0 / 3.0 * (da / 4.0).tan();
    for i in 0..steps {
        let s = a0 + i as f32 * da;
        let e = s + da;
        let (x0, y0) = pt(cx, cy, r, s);
        let (x3, y3) = pt(cx, cy, r, e);
        // Tangent of the circle at an angle is (cos a, sin a) for this angle convention.
        let c1 = (x0 + k * r * s.cos(), y0 + k * r * s.sin());
        let c2 = (x3 - k * r * e.cos(), y3 - k * r * e.sin());
        pb.cubic_to(c1.0, c1.1, c2.0, c2.1, x3, y3);
    }
}

fn sector(cx: f32, cy: f32, rin: f32, rout: f32, a0: f32, a1: f32) -> Option<tiny_skia::Path> {
    let po = GAP / rout;
    let pi = GAP / rin;
    let mut pb = PathBuilder::new();
    let (x0, y0) = pt(cx, cy, rout, a0 + po);
    pb.move_to(x0, y0);
    arc(&mut pb, cx, cy, rout, a0 + po, a1 - po);
    let (x2, y2) = pt(cx, cy, rin, a1 - pi);
    pb.line_to(x2, y2);
    arc(&mut pb, cx, cy, rin, a1 - pi, a0 + pi);
    pb.close();
    pb.finish()
}

fn circle(cx: f32, cy: f32, r: f32) -> Option<tiny_skia::Path> {
    PathBuilder::from_circle(cx, cy, r)
}

fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let k = 0.552_284_75 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

// ───────────────────────────── text ─────────────────────────────

static LATIN: &[u8] = include_bytes!("../fonts/plex-sans-latin-500.ttf");
static CYRILLIC: &[u8] = include_bytes!("../fonts/plex-sans-cyrillic-500.ttf");

struct Fonts {
    latin: FontRef<'static>,
    cyrillic: FontRef<'static>,
}

impl Fonts {
    fn load() -> Self {
        Self { latin: FontRef::try_from_slice(LATIN).expect("embedded font"), cyrillic: FontRef::try_from_slice(CYRILLIC).expect("embedded font") }
    }

    fn pick(&self, c: char) -> &FontRef<'static> {
        if self.latin.glyph_id(c).0 != 0 || self.cyrillic.glyph_id(c).0 == 0 { &self.latin } else { &self.cyrillic }
    }

    /// Width of `text` at `size` px with `spacing` px after every letter.
    fn width(&self, text: &str, size: f32, spacing: f32) -> f32 {
        let mut x = 0.0;
        let mut prev: Option<(usize, ab_glyph::GlyphId)> = None;
        for c in text.chars() {
            let f = self.pick(c);
            let key = f as *const _ as usize;
            let id = f.glyph_id(c);
            let k = size / f.units_per_em().unwrap_or(1000.0);
            if let Some((pk, pid)) = prev {
                if pk == key {
                    x += f.kern_unscaled(pid, id) * k;
                }
            }
            x += f.h_advance_unscaled(id) * k + spacing;
            prev = Some((key, id));
        }
        (x - if text.is_empty() { 0.0 } else { spacing }).max(0.0)
    }

    /// Outline of `text` with its baseline at `y` and its left edge at `x`.
    fn path(&self, text: &str, size: f32, spacing: f32, x: f32, y: f32) -> Option<tiny_skia::Path> {
        let mut pb = PathBuilder::new();
        let mut pen = x;
        let mut prev: Option<(usize, ab_glyph::GlyphId)> = None;
        for c in text.chars() {
            let f = self.pick(c);
            let key = f as *const _ as usize;
            let id = f.glyph_id(c);
            let k = size / f.units_per_em().unwrap_or(1000.0);
            if let Some((pk, pid)) = prev {
                if pk == key {
                    pen += f.kern_unscaled(pid, id) * k;
                }
            }
            if let Some(o) = f.outline(id) {
                let mut last: Option<(f32, f32)> = None;
                let map = |p: ab_glyph::Point| (pen + p.x * k, y - p.y * k);
                for curve in &o.curves {
                    let start = match curve {
                        OutlineCurve::Line(a, _) => map(*a),
                        OutlineCurve::Quad(a, _, _) => map(*a),
                        OutlineCurve::Cubic(a, _, _, _) => map(*a),
                    };
                    if last.map_or(true, |l| (l.0 - start.0).abs() > 0.001 || (l.1 - start.1).abs() > 0.001) {
                        if last.is_some() {
                            pb.close();
                        }
                        pb.move_to(start.0, start.1);
                    }
                    last = Some(match curve {
                        OutlineCurve::Line(_, b) => {
                            let b = map(*b);
                            pb.line_to(b.0, b.1);
                            b
                        }
                        OutlineCurve::Quad(_, b, c) => {
                            let (b, c) = (map(*b), map(*c));
                            pb.quad_to(b.0, b.1, c.0, c.1);
                            c
                        }
                        OutlineCurve::Cubic(_, b, c, d) => {
                            let (b, c, d) = (map(*b), map(*c), map(*d));
                            pb.cubic_to(b.0, b.1, c.0, c.1, d.0, d.1);
                            d
                        }
                    });
                }
                if last.is_some() {
                    pb.close();
                }
            }
            pen += f.h_advance_unscaled(id) * k + spacing;
            prev = Some((key, id));
        }
        pb.finish()
    }
}

/// Splits a label into at most two lines at a space near the middle.
fn lines(label: &str, max: usize) -> Vec<String> {
    if label.chars().count() <= max || !label.contains(' ') {
        return vec![label.to_string()];
    }
    let words: Vec<&str> = label.split(' ').collect();
    let (mut best, mut diff) = (1, usize::MAX);
    for i in 1..words.len() {
        let a = words[..i].join(" ").chars().count();
        let b = words[i..].join(" ").chars().count();
        let d = a.abs_diff(b);
        if d < diff {
            diff = d;
            best = i;
        }
    }
    vec![words[..best].join(" "), words[best..].join(" ")]
}

// ───────────────────────────── drawing ─────────────────────────────

pub struct Renderer {
    fonts: Fonts,
    trees: HashMap<(String, String), resvg::usvg::Tree>,
    shadow: Option<(String, Pixmap)>,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    pub fn new() -> Self {
        Self { fonts: Fonts::load(), trees: HashMap::new(), shadow: None }
    }

    /// Frees what is only needed while the ring is shown (the shadow bitmap).
    pub fn release(&mut self) {
        self.shadow = None;
    }

    /// Paints the scene. `scale` is the monitor scale (1.0, 1.25, ...), `grow` the size of the ring while it appears (1.0 at rest).
    pub fn render(&mut self, s: &Scene, scale: f32, grow: f32) -> Pixmap {
        let pw = (W * scale).ceil() as u32;
        let ph = (H * scale).ceil() as u32;
        let mut pm = Pixmap::new(pw, ph).expect("pixmap");
        let pal = palette(s.dark);
        let base = Transform::from_scale(scale, scale);
        let anim = base.pre_concat(Transform::from_translate(s.cx, s.cy)).pre_concat(Transform::from_scale(grow, grow)).pre_concat(Transform::from_translate(-s.cx, -s.cy));
        let placed = place(&s.segs);

        self.draw_shadow(&mut pm, s, &placed, scale);

        for p in &placed {
            let (rin, rout) = radii(p.second_ring);
            let on = s.active.as_deref() == Some(p.seg.id.as_str());
            if let Some(path) = sector(s.cx, s.cy, rin, rout, p.a0, p.a1) {
                self.fill_segment(&mut pm, &path, on, &pal, anim);
            }
            let (tx, ty) = pt(s.cx, s.cy, (rin + rout) / 2.0, (p.a0 + p.a1) / 2.0);
            let ink = if on { pal.on_accent } else { pal.text };
            let ink2 = if on { pal.on_accent } else { pal.text2 };
            match p.seg.icon {
                Some(icon) => {
                    let ls = lines(&p.seg.label, 11);
                    let top = ty - 6.0 - (ls.len() as f32 - 1.0) * 6.0;
                    self.icon(&mut pm, icon, tx, top - 4.0, 20.0, ink2, anim);
                    for (i, l) in ls.iter().enumerate() {
                        self.label(&mut pm, l, 11.0, tx, top + 16.0 + i as f32 * 13.0, ink2, anim);
                    }
                }
                None => self.format_text(&mut pm, &p.seg.label, tx, ty, ink, anim),
            }
        }

        // Centre.
        let on = s.active.as_deref() == Some("center");
        if let Some(c) = circle(s.cx, s.cy, R_CENTER) {
            let fill = if on { pal.accent } else { pal.raised };
            pm.fill_path(&c, &paint(fill), FillRule::Winding, anim, None);
            if !on {
                pm.stroke_path(&c, &paint(pal.line), &Stroke { width: 1.0, ..Default::default() }, anim, None);
            }
        }
        let ink = if on { pal.on_accent } else { pal.text2 };
        self.icon(&mut pm, s.center_icon, s.cx, s.cy - 8.0, 22.0, ink, anim);
        self.label(&mut pm, &s.center_label, 11.0, s.cx, s.cy + 24.0, ink, anim);

        self.caption(&mut pm, s, &pal, base, grow);

        // Every pixel gets at least 1/255 of alpha: Windows lets the mouse and a drag through pixels with none, and
        // the empty parts of the window must catch a drop so that it cannot fall on the window below.
        for px in pm.data_mut().chunks_exact_mut(4) {
            if px[3] == 0 {
                px[3] = 1;
            }
        }
        pm
    }

    fn fill_segment(&self, pm: &mut Pixmap, path: &tiny_skia::Path, on: bool, pal: &Palette, t: Transform) {
        if on {
            pm.fill_path(path, &paint(pal.accent), FillRule::Winding, t, None);
        } else {
            pm.fill_path(path, &paint(pal.card), FillRule::Winding, t, None);
            pm.stroke_path(path, &paint(pal.line), &Stroke { width: 1.0, ..Default::default() }, t, None);
        }
    }

    fn format_text(&self, pm: &mut Pixmap, text: &str, cx: f32, cy: f32, color: [u8; 4], t: Transform) {
        let size = 15.0;
        let spacing = size * 0.02;
        let w = self.fonts.width(text, size, spacing);
        // Centred on the capitals (the page ring centres on the em box, which looks the same for upper case).
        if let Some(p) = self.fonts.path(text, size, spacing, cx - w / 2.0, cy + size * 0.35) {
            pm.fill_path(&p, &paint(color), FillRule::Winding, t, None);
            // The page asks for weight 600 and only 500 is shipped, so the browser thickened it slightly: same here.
            pm.stroke_path(&p, &paint(color), &Stroke { width: 0.3, ..Default::default() }, t, None);
        }
    }

    /// Text centred on `cx` with its baseline at `y`.
    fn label(&self, pm: &mut Pixmap, text: &str, size: f32, cx: f32, y: f32, color: [u8; 4], t: Transform) {
        let w = self.fonts.width(text, size, 0.0);
        if let Some(p) = self.fonts.path(text, size, 0.0, cx - w / 2.0, y) {
            pm.fill_path(&p, &paint(color), FillRule::Winding, t, None);
        }
    }

    /// Lucide icon of `size` px centred on (cx, cy); the stroke is 1.5 of 24 units like the page icons.
    fn icon(&mut self, pm: &mut Pixmap, name: &str, cx: f32, cy: f32, size: f32, color: [u8; 4], t: Transform) {
        let Some(inner) = crate::ring_icons::inner(name) else { return };
        let key = (name.to_string(), hex(color));
        if !self.trees.contains_key(&key) {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="{}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
                hex(color),
                inner
            );
            let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()) else { return };
            self.trees.insert(key.clone(), tree);
        }
        let tree = &self.trees[&key];
        let k = size / 24.0;
        let at = t.pre_concat(Transform::from_translate(cx - size / 2.0, cy - size / 2.0)).pre_concat(Transform::from_scale(k, k));
        resvg::render(tree, at, &mut pm.as_mut());
    }

    fn caption(&self, pm: &mut Pixmap, s: &Scene, pal: &Palette, base: Transform, grow: f32) {
        if s.caption.is_empty() {
            return;
        }
        let size = 13.0;
        let w = self.fonts.width(&s.caption, size, 0.0);
        let (bw, bh) = (w + 28.0 + 2.0, 32.0);
        let outer = outer_radius(s.segs.len());
        let top = (s.cy - outer - 34.0).max(4.0);
        let left = (s.cx - bw / 2.0).clamp(2.0, W - bw - 2.0);
        // The caption fades and moves with the ring but is not scaled: it is text.
        let _ = grow;
        if let Some(r) = round_rect(left, top, bw, bh, 14.0) {
            pm.fill_path(&r, &paint(pal.card), FillRule::Winding, base, None);
            pm.stroke_path(&r, &paint(pal.line), &Stroke { width: 1.0, ..Default::default() }, base, None);
        }
        if let Some(p) = self.fonts.path(&s.caption, size, 0.0, left + 15.0, top + 21.0) {
            pm.fill_path(&p, &paint(pal.text), FillRule::Winding, base, None);
        }
    }

    // ───── shadow: `drop-shadow(0 6px 18px rgba(0,0,0,.28))` of the page ring ─────

    fn draw_shadow(&mut self, pm: &mut Pixmap, s: &Scene, placed: &[Placed], scale: f32) {
        let key = format!("{}|{}|{:.1}|{:.1}", placed.len(), scale, s.cx, s.cy);
        if self.shadow.as_ref().map(|(k, _)| k != &key).unwrap_or(true) {
            // Drawn and blurred at half size: the blur is soft anyway.
            let hs = scale / 2.0;
            let w = (W * hs).ceil() as u32;
            let h = (H * hs).ceil() as u32;
            let mut mask = Pixmap::new(w, h).expect("mask");
            let t = Transform::from_scale(hs, hs);
            let black = paint([0, 0, 0, 255]);
            for p in placed {
                let (rin, rout) = radii(p.second_ring);
                if let Some(path) = sector(s.cx, s.cy, rin, rout, p.a0, p.a1) {
                    mask.fill_path(&path, &black, FillRule::Winding, t, None);
                }
            }
            if let Some(c) = circle(s.cx, s.cy, R_CENTER) {
                mask.fill_path(&c, &black, FillRule::Winding, t, None);
            }
            blur_alpha(&mut mask, 9.0 * hs);
            self.shadow = Some((key, mask));
        }
        if let Some((_, mask)) = &self.shadow {
            let ts = Transform::from_row(2.0, 0.0, 0.0, 2.0, 0.0, 6.0 * scale);
            let pp = PixmapPaint { opacity: 0.28, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
            pm.draw_pixmap(0, 0, mask.as_ref(), &pp, ts, None);
        }
    }
}

/// Gaussian-like blur (three box passes) of the alpha channel of a black bitmap.
fn blur_alpha(pm: &mut Pixmap, sigma: f32) {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut a: Vec<f32> = pm.data().chunks_exact(4).map(|p| p[3] as f32).collect();
    let d = ((sigma * 3.0 * (TAU / 2.0).sqrt() / 4.0 + 0.5).floor() as usize).max(1);
    let mut tmp = vec![0.0f32; a.len()];
    for _ in 0..3 {
        box_pass(&a, &mut tmp, w, h, d, true);
        box_pass(&tmp, &mut a, w, h, d, false);
    }
    for (px, v) in pm.data_mut().chunks_exact_mut(4).zip(a) {
        px.copy_from_slice(&[0, 0, 0, v.round().clamp(0.0, 255.0) as u8]);
    }
}

fn box_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, d: usize, horizontal: bool) {
    let r = (d / 2) as isize;
    let inv = 1.0 / d as f32;
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    for l in 0..lines {
        let idx = |i: isize| -> usize { if horizontal { l * w + i as usize } else { i as usize * w + l } };
        // Outside the bitmap there is nothing, so the edge counts as zero.
        let get = |i: isize| -> f32 { if i < 0 || i >= len as isize { 0.0 } else { src[idx(i)] } };
        let mut sum = 0.0;
        for i in -r..(d as isize - r) {
            sum += get(i);
        }
        for i in 0..len as isize {
            dst[idx(i)] = sum * inv;
            sum += get(i + d as isize - r) - get(i - r);
        }
    }
}

/// BGRA premultiplied rows as `UpdateLayeredWindow` wants them.
pub fn to_bgra(pm: &Pixmap, out: &mut [u8]) {
    for (s, d) in pm.data().chunks_exact(4).zip(out.chunks_exact_mut(4)) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = s[3];
    }
}
