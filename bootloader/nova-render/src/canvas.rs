//! A software pixel canvas (0x00RRGGBB, row-major) with clipped, alpha-blended shapes.

use crate::theme::Rgb;
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Range;

/// An integer rectangle; `w`/`h` of zero or less means empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PxRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl PxRect {
    /// The part of `self` inside `other` (empty, with `w` or `h` of 0, when they do not overlap).
    pub fn intersect(self, other: PxRect) -> PxRect {
        let x0 = (self.x as i64).max(other.x as i64);
        let y0 = (self.y as i64).max(other.y as i64);
        let x1 = (self.x as i64 + (self.w as i64).max(0)).min(other.x as i64 + (other.w as i64).max(0));
        let y1 = (self.y as i64 + (self.h as i64).max(0)).min(other.y as i64 + (other.h as i64).max(0));
        let c = |v: i64| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        PxRect { x: c(x0), y: c(y0), w: c((x1 - x0).max(0)), h: c((y1 - y0).max(0)) }
    }
}

#[derive(Clone)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    /// Drawing outside this rectangle is ignored; `None` means the whole canvas.
    clip_rect: Option<PxRect>,
    /// What glass draws keep between frames.
    pub(crate) glass: crate::glass::GlassCache,
}

fn pack_rgb(c: Rgb) -> u32 {
    (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32
}

fn mix(src: u8, dst: u8, a: u32) -> u8 {
    ((src as u32 * a + dst as u32 * (255 - a) + 127) / 255) as u8
}

/// `c` blended over the packed pixel `d` with `alpha` 0-255.
fn blend_px(d: u32, c: Rgb, alpha: u8) -> u32 {
    let a = alpha as u32;
    pack_rgb(Rgb(mix(c.0, (d >> 16) as u8, a), mix(c.1, (d >> 8) as u8, a), mix(c.2, d as u8, a)))
}

/// How a fill blends one colour at one alpha over spans of pixels.
#[allow(clippy::large_enum_variant)] // one on the stack per fill
enum Paint {
    Skip,
    Solid(u32),
    /// Per pixel, for small fills.
    Mix(Rgb, u8),
    /// For large fills: every channel's result for each destination value (red, green, blue),
    /// worked out once, so a pixel costs three lookups instead of three multiplies and divides.
    /// The same results as [`blend_px`].
    Table([[u8; 256]; 3]),
}

impl Paint {
    /// `pixels` is about how many pixels will be painted, to choose the cheaper way.
    fn new(c: Rgb, alpha: u8, pixels: usize) -> Paint {
        match alpha {
            0 => Paint::Skip,
            // Same result as blending at 255, which gives the source colour exactly.
            255 => Paint::Solid(pack_rgb(c)),
            _ if pixels < 1024 => Paint::Mix(c, alpha),
            _ => {
                let mut t = [[0u8; 256]; 3];
                for d in 0..256 {
                    t[0][d] = mix(c.0, d as u8, alpha as u32);
                    t[1][d] = mix(c.1, d as u8, alpha as u32);
                    t[2][d] = mix(c.2, d as u8, alpha as u32);
                }
                Paint::Table(t)
            }
        }
    }

    fn span(&self, span: &mut [u32]) {
        match self {
            Paint::Skip => {}
            Paint::Solid(v) => span.fill(*v),
            Paint::Mix(c, a) => span.iter_mut().for_each(|p| *p = blend_px(*p, *c, *a)),
            Paint::Table([r, g, b]) => span.iter_mut().for_each(|p| {
                let d = *p;
                *p = (r[(d >> 16) as u8 as usize] as u32) << 16 | (g[(d >> 8) as u8 as usize] as u32) << 8 | b[d as u8 as usize] as u32;
            }),
        }
    }
}

/// One anti-aliased pixel at a rounded corner: blended with `cov` (0-1) of the fill's alpha.
#[derive(Debug, Clone, Copy)]
struct EdgePx {
    x: i32,
    cov: f32,
    /// `cov` applied to the alpha the mask was made with.
    alpha: u8,
}

/// The pixels of one row of a [`RoundMask`]: its edge pixels and the span `start..end` filled
/// whole.
#[derive(Debug, Clone)]
struct MaskRow {
    edges: Range<u32>,
    start: i32,
    end: i32,
}

/// Which pixels of a rounded rect are covered, and how much, on one canvas size and clip rect:
/// the corner maths (floats, done in software on UEFI) worked out once, so a rect drawn every
/// frame (a panel over a live background) costs no more than a plain fill. Made by
/// [`RoundMask::new`], drawn by [`Canvas::fill_mask`].
#[derive(Debug, Clone)]
pub struct RoundMask {
    rect: PxRect,
    radius: u16,
    /// The canvas's drawable area it was made for.
    bounds: (i64, i64, i64, i64),
    /// The alpha the edge pixels' `alpha` is worked out for.
    alpha: u8,
    y0: i32,
    /// `None` when there is nothing to round: then `plain` (or nothing) is filled.
    rows: Option<Vec<MaskRow>>,
    plain: Option<PxRect>,
    edges: Vec<EdgePx>,
}

impl RoundMask {
    /// Whether this mask was made for `canvas`'s current size and clip rect.
    pub(crate) fn fits(&self, canvas: &Canvas) -> bool {
        self.bounds == canvas.bounds()
    }

    /// The rounded rect `r` with corner `radius` as [`Canvas::fill_round_rect_alpha`] draws it on
    /// `canvas` (its size and current clip rect); edge alphas are worked out for opacity 255.
    pub fn new(canvas: &Canvas, r: PxRect, radius: u16) -> RoundMask {
        Self::with_alpha(canvas, r, radius, 255)
    }

    /// [`new`](Self::new) with edge alphas worked out for `alpha`, the one it will mostly be drawn with.
    pub fn with_alpha(canvas: &Canvas, r: PxRect, radius: u16, alpha: u8) -> RoundMask {
        let mut m = RoundMask { rect: r, radius, bounds: canvas.bounds(), alpha, y0: 0, rows: None, plain: None, edges: Vec::new() };
        let Some((x0, x1, y0, y1)) = canvas.clip(r) else { return m };
        let rad = (radius as i32).min(r.w / 2).min(r.h / 2);
        if rad <= 0 {
            m.plain = Some(r);
            return m;
        }
        let a = alpha as f32;
        let rf = rad as f32;
        // Corner circle centres, relative to the rect's own origin.
        let (left, right) = (rad as f32, (r.w - rad) as f32);
        let (top, bottom) = (rad as f32, (r.h - rad) as f32);
        // Squared distances from a corner centre at which a pixel is surely fully covered, or not at
        // all: `sqrt` is far closer than this 1.5 px margin to the true root (see the tests), so the
        // coverage formula would give exactly 1 or 0 there. Only the pixels between need `sqrt`.
        let full = if rf > 1.5 { (rf - 1.5) * (rf - 1.5) } else { -1.0 };
        let none = (rf + 1.5) * (rf + 1.5);
        let px = |x: i32| (x as i64 - r.x as i64) as f32 + 0.5;
        let mut rows = Vec::with_capacity((y1 - y0) as usize);
        let edges = &mut m.edges;
        // Coverage is 1 wherever dx or dy is 0: pixel centres are at least half a pixel inside the
        // rect, so the distance to the nearest corner centre's axis is at most `rad - 0.5`.
        for y in y0..y1 {
            let py = (y as i64 - r.y as i64) as f32 + 0.5;
            let cy = if py < top { top } else if py > bottom { bottom } else { py };
            let dy = py - cy;
            let first = edges.len() as u32;
            if dy == 0.0 {
                rows.push(MaskRow { edges: first..first, start: x0, end: x1 });
                continue;
            }
            // `true` once the pixel at `px` (in a corner column, distance `dx` from its centre)
            // is fully covered; before that it is blended by its coverage (nothing when none).
            let mut corner = |x: i32, dx: f32| {
                let d2 = dx * dx + dy * dy;
                if d2 <= full {
                    return true;
                }
                if d2 < none {
                    let cov = (rf - sqrt(d2) + 0.5).clamp(0.0, 1.0);
                    edges.push(EdgePx { x, cov, alpha: (a * cov + 0.5) as u8 });
                }
                false
            };
            // Coverage only grows from the rect's edges towards its middle (where dx is 0), so walk
            // in from the left and from the right until it is full; everything between is filled.
            let mut start = x0;
            while start < x1 && px(start) < left && !corner(start, px(start) - left) {
                start += 1;
            }
            let mut end = x1;
            while end > start && px(end - 1) > right && !corner(end - 1, px(end - 1) - right) {
                end -= 1;
            }
            rows.push(MaskRow { edges: first..edges.len() as u32, start, end });
        }
        m.y0 = y0;
        m.rows = Some(rows);
        m
    }
}

/// Opacity 0-100 (as in the theme file) to 0-255.
pub fn opacity_to_alpha(opacity: u8) -> u8 {
    ((opacity.min(100) as u32 * 255 + 50) / 100) as u8
}

/// Square root without std; only used for corner coverage. Gives bit for bit the result of 24 Newton
/// steps from `x / 2` (what the boot screen and the app have always drawn with), but stops as soon as
/// the steps settle on one value or flip between two: every later step repeats them, so step 24 is
/// known. Floats are done in software on UEFI, so every step saved counts.
fn sqrt(x: f32) -> f32 {
    const STEPS: u32 = 24;
    if !(x > 0.0) {
        return 0.0;
    }
    let mut g = if x > 1.0 { x / 2.0 } else { 1.0 };
    let mut before = f32::NAN;
    for step in 1..=STEPS {
        let next = 0.5 * (g + x / g);
        if next == g {
            return g;
        }
        if next == before {
            // ..., before, g, before, g, ...: step `step` gives `before` again, step `step + 1` `g`.
            return if (STEPS - step) % 2 == 0 { next } else { g };
        }
        before = g;
        g = next;
    }
    g
}

impl Canvas {
    pub fn new(w: u32, h: u32, fill: Rgb) -> Canvas {
        let n = (w as usize).saturating_mul(h as usize);
        Canvas { width: w, height: h, pixels: vec![pack_rgb(fill); n], clip_rect: None, glass: Default::default() }
    }

    /// Limits all later drawing to `r` (within the canvas); `None` allows the whole canvas again.
    pub fn set_clip(&mut self, r: Option<PxRect>) {
        self.clip_rect = r;
    }

    /// The pixel at `(x, y)`; black when outside the canvas.
    pub fn get(&self, x: u32, y: u32) -> Rgb {
        if x >= self.width || y >= self.height {
            return Rgb(0, 0, 0);
        }
        let v = self.pixels[y as usize * self.width as usize + x as usize];
        Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    /// The drawable area as half-open ranges `(x0, x1, y0, y1)`: the canvas, cut to the clip rect.
    fn bounds(&self) -> (i64, i64, i64, i64) {
        let (mut x0, mut x1, mut y0, mut y1) = (0, self.width as i64, 0, self.height as i64);
        if let Some(r) = self.clip_rect {
            x0 = x0.max(r.x as i64);
            y0 = y0.max(r.y as i64);
            x1 = x1.min(r.x as i64 + (r.w as i64).max(0));
            y1 = y1.min(r.y as i64 + (r.h as i64).max(0));
        }
        (x0, x1, y0, y1)
    }

    /// Blends `c` over the pixel with `alpha` 0-255. Outside the canvas or the clip rect this does nothing.
    pub fn blend(&mut self, x: i32, y: i32, c: Rgb, alpha: u8) {
        let (x0, x1, y0, y1) = self.bounds();
        let (xi, yi) = (x as i64, y as i64);
        if alpha == 0 || xi < x0 || yi < y0 || xi >= x1 || yi >= y1 {
            return;
        }
        let i = y as usize * self.width as usize + x as usize;
        self.pixels[i] = blend_px(self.pixels[i], c, alpha);
    }

    /// Blends `c` through a block of coverage values `width` wide (rows one after the other) with
    /// its top left at `(left, top)`, each coverage first mapped by `alpha`: what [`blend`](Self::blend)
    /// for every value gives, with the clipping worked out per row instead of per pixel.
    pub(crate) fn blend_coverage(&mut self, left: i64, top: i64, width: usize, coverage: &[u8], c: Rgb, alpha: impl Fn(u8) -> u8) {
        if width == 0 {
            return;
        }
        let (x0, x1, y0, y1) = self.bounds();
        for (gy, row) in coverage.chunks(width).enumerate() {
            let y = top + gy as i64;
            if y < y0 || y >= y1 {
                continue;
            }
            let (gx0, gx1) = ((x0 - left).max(0), (x1 - left).min(row.len() as i64));
            if gx0 >= gx1 {
                continue;
            }
            let base = y as usize * self.width as usize + left.wrapping_add(gx0) as usize;
            let out = &mut self.pixels[base..base + (gx1 - gx0) as usize];
            for (p, &cov) in out.iter_mut().zip(&row[gx0 as usize..gx1 as usize]) {
                let a = alpha(cov);
                if a != 0 {
                    *p = blend_px(*p, c, a);
                }
            }
        }
    }

    /// `r` clipped to the canvas and the clip rect as half-open ranges `(x0, x1, y0, y1)`, `None` when empty.
    pub(crate) fn clip(&self, r: PxRect) -> Option<(i32, i32, i32, i32)> {
        if r.w <= 0 || r.h <= 0 {
            return None;
        }
        let (bx0, bx1, by0, by1) = self.bounds();
        let x0 = (r.x as i64).max(bx0);
        let y0 = (r.y as i64).max(by0);
        let x1 = (r.x as i64 + r.w as i64).min(bx1);
        let y1 = (r.y as i64 + r.h as i64).min(by1);
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        Some((x0 as i32, x1 as i32, y0 as i32, y1 as i32))
    }

    /// Blends `c` with `alpha` over pixels `x0..x1` of row `y`, which must already be clipped.
    fn fill_span(&mut self, y: i32, x0: i32, x1: i32, paint: &Paint) {
        let row = y as usize * self.width as usize;
        paint.span(&mut self.pixels[row + x0 as usize..row + x1 as usize]);
    }

    /// The current clip rect.
    pub fn clip_rect(&self) -> Option<PxRect> {
        self.clip_rect
    }

    /// Fills `r` with `c`; `opacity` is 0-100 percent.
    pub fn fill_rect(&mut self, r: PxRect, c: Rgb, opacity: u8) {
        self.fill_rect_alpha(r, c, opacity_to_alpha(opacity))
    }

    /// Fills `r` with `c` blended with `a` 0-255.
    pub fn fill_rect_alpha(&mut self, r: PxRect, c: Rgb, a: u8) {
        let Some((x0, x1, y0, y1)) = self.clip(r) else { return };
        let paint = Paint::new(c, a, (x1 - x0) as usize * (y1 - y0) as usize);
        for y in y0..y1 {
            self.fill_span(y, x0, x1, &paint);
        }
    }

    /// Like [`fill_rect`](Self::fill_rect) with anti-aliased rounded corners.
    pub fn fill_round_rect(&mut self, r: PxRect, radius: u16, c: Rgb, opacity: u8) {
        self.fill_round_rect_alpha(r, radius, c, opacity_to_alpha(opacity))
    }

    /// Like [`fill_round_rect`](Self::fill_round_rect) with `alpha` 0-255.
    pub fn fill_round_rect_alpha(&mut self, r: PxRect, radius: u16, c: Rgb, alpha: u8) {
        if alpha == 0 || self.clip(r).is_none() {
            return;
        }
        let mask = RoundMask::new(self, r, radius);
        self.fill_mask(&mask, c, alpha);
    }

    /// Fills the rounded rect `mask` was made for with `c` at `alpha` 0-255, exactly as
    /// [`fill_round_rect_alpha`](Self::fill_round_rect_alpha) does, with integers only (and a
    /// float multiply per edge pixel when `alpha` is not the one the mask was made with). A mask
    /// made for another canvas size or clip rect is made anew.
    pub fn fill_mask(&mut self, mask: &RoundMask, c: Rgb, alpha: u8) {
        if alpha == 0 {
            return;
        }
        if mask.bounds != self.bounds() {
            let fresh = RoundMask::new(self, mask.rect, mask.radius);
            return self.fill_mask(&fresh, c, alpha);
        }
        let Some(rows) = &mask.rows else {
            if let Some(r) = mask.plain {
                self.fill_rect_alpha(r, c, alpha);
            }
            return;
        };
        let area: usize = rows.iter().map(|r| (r.end - r.start).max(0) as usize).sum();
        let paint = Paint::new(c, alpha, area);
        let a = alpha as f32;
        for (y, row) in (mask.y0..).zip(rows) {
            for e in &mask.edges[row.edges.start as usize..row.edges.end as usize] {
                let ea = if alpha == mask.alpha { e.alpha } else { (a * e.cov + 0.5) as u8 };
                self.blend(e.x, y, c, ea);
            }
            if row.end > row.start {
                self.fill_span(y, row.start, row.end, &paint);
            }
        }
    }

    /// A `t` pixel wide border just inside `r`, with anti-aliased rounded corners of `radius`
    /// (the inner edge rounded by `radius - t`), blended with `alpha` 0-255. Straight parts are
    /// filled as rectangles; only the corner squares are worked out pixel by pixel.
    pub fn stroke_round_rect(&mut self, r: PxRect, radius: u16, t: i32, c: Rgb, alpha: u8) {
        if r.w <= 0 || r.h <= 0 || t <= 0 || alpha == 0 {
            return;
        }
        if t as i64 * 2 >= r.w.min(r.h) as i64 {
            return self.fill_round_rect_alpha(r, radius, c, alpha);
        }
        let rad = (radius as i32).min(r.w / 2).min(r.h / 2);
        let k = rad.max(t);
        let (x, y, w, h) = (r.x as i64, r.y as i64, r.w as i64, r.h as i64);
        let (k6, t6) = (k as i64, t as i64);
        let rect = |x: i64, y: i64, w: i64, h: i64| PxRect {
            x: x.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            y: y.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            w: w.clamp(0, i32::MAX as i64) as i32,
            h: h.clamp(0, i32::MAX as i64) as i32,
        };
        for side in [
            rect(x + k6, y, w - 2 * k6, t6),
            rect(x + k6, y + h - t6, w - 2 * k6, t6),
            rect(x, y + k6, t6, h - 2 * k6),
            rect(x + w - t6, y + k6, t6, h - 2 * k6),
        ] {
            self.fill_rect_alpha(side, c, alpha);
        }
        // Coverage of a pixel centre (px, py), relative to the rect, by the rounded rect `w` x `h`
        // at `o` (both edges inset by `o`) with corner radius `rr`.
        let cover = |px: f32, py: f32, o: f32, rr: f32| -> f32 {
            let (l, tp, rt, bt) = (o, o, w as f32 - o, h as f32 - o);
            if px < l || py < tp || px > rt || py > bt {
                return 0.0;
            }
            let cx = px.clamp(l + rr, rt - rr);
            let cy = py.clamp(tp + rr, bt - rr);
            let (dx, dy) = (px - cx, py - cy);
            if dx == 0.0 && dy == 0.0 {
                return 1.0;
            }
            (rr - sqrt(dx * dx + dy * dy) + 0.5).clamp(0.0, 1.0)
        };
        let (rf, inner) = (rad as f32, (rad - t).max(0) as f32);
        for (cx0, cy0) in [(0, 0), (w - k6, 0), (0, h - k6), (w - k6, h - k6)] {
            // Only the visible part of the corner square.
            let Some((bx0, bx1, by0, by1)) = self.clip(rect(x + cx0, y + cy0, k6, k6)) else { continue };
            for by in by0..by1 {
                let py = (by as i64 - y) as f32 + 0.5;
                for bx in bx0..bx1 {
                    let px = (bx as i64 - x) as f32 + 0.5;
                    let cov = cover(px, py, 0.0, rf) - cover(px, py, t as f32, inner);
                    if cov > 0.0 {
                        self.blend(bx, by, c, (alpha as f32 * cov.min(1.0) + 0.5) as u8);
                    }
                }
            }
        }
    }
}

/// Byte order of a 32-bit framebuffer pixel, as UEFI GOP names it (lowest byte first).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelOrder {
    /// Red, green, blue, reserved: `0x00BBGGRR` as a little-endian `u32`.
    Rgb,
    /// Blue, green, red, reserved: `0x00RRGGBB`, the canvas's own layout.
    Bgr,
}

/// Copies `c` into a framebuffer `out` whose rows are `stride` pixels apart, converting to `order`.
/// Padding past the width is left untouched; rows (or columns past `stride`) that do not fit in `out`
/// are skipped, so a framebuffer smaller than the canvas is never overrun.
pub fn pack(c: &Canvas, order: PixelOrder, stride: u32, out: &mut [u32]) {
    pack_rows(c, order, stride, out, 0..c.height as usize);
}

/// [`pack`] for the canvas rows in `rows` only (rows past the canvas are ignored).
pub fn pack_rows(c: &Canvas, order: PixelOrder, stride: u32, out: &mut [u32], rows: Range<usize>) {
    let (w, stride) = (c.width as usize, stride as usize);
    let cols = w.min(stride);
    if cols == 0 {
        return;
    }
    let rows = rows.start..rows.end.min(c.pixels.len() / w);
    for y in rows {
        let src = &c.pixels[y * w..(y + 1) * w];
        let start = y * stride;
        let Some(dst) = out.get_mut(start..start + cols) else { break };
        match order {
            PixelOrder::Bgr => dst.copy_from_slice(&src[..cols]),
            PixelOrder::Rgb => {
                for (d, &p) in dst.iter_mut().zip(src) {
                    *d = (p & 0x0000_ff00) | (p >> 16 & 0xff) | (p & 0xff) << 16;
                }
            }
        }
    }
}

/// The rows of `cur` (rows of `width` pixels) that differ from `prev`, as runs of consecutive
/// changed rows. Without a previous frame, or one of another size, every row is one run. Used to
/// copy only what changed to the screen.
pub fn changed_rows(prev: Option<&[u32]>, cur: &[u32], width: usize) -> Vec<Range<usize>> {
    if width == 0 || cur.is_empty() {
        return Vec::new();
    }
    let height = cur.len() / width;
    let prev = match prev {
        Some(p) if p.len() == cur.len() => p,
        _ => return vec![0..height],
    };
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (y, (a, b)) in prev.chunks_exact(width).zip(cur.chunks_exact(width)).enumerate() {
        if a == b {
            continue;
        }
        match runs.last_mut() {
            Some(r) if r.end == y => r.end = y + 1,
            _ => runs.push(y..y + 1),
        }
    }
    runs
}

/// Which screen mode to draw in. The firmware's `current` mode is kept when it is at least 1024x768;
/// otherwise the largest `offered` mode (by area, first on a tie) up to 1920x1080 that is larger than
/// the current one. Returns its index in `offered`, or `None` to keep the current mode.
pub fn pick_mode(current: (u32, u32), offered: &[(u32, u32)]) -> Option<usize> {
    if current.0 >= 1024 && current.1 >= 768 {
        return None;
    }
    let area = |(w, h): (u32, u32)| w as u64 * h as u64;
    let mut best: Option<usize> = None;
    for (i, &m) in offered.iter().enumerate() {
        let fits = m.0 <= 1920 && m.1 <= 1080 && area(m) > area(current);
        if fits && best.map_or(true, |b| area(m) > area(offered[b])) {
            best = Some(i);
        }
    }
    best
}

/// When to set the screen mode again before drawing. Firmware that joins several screens (the EDK2/AMI
/// ConSplitter) caches its mode info and only refreshes it on its own SetMode, so after the text console
/// or a started app changed the mode the info can look unchanged while it is not. The first draw after
/// text mode therefore always sets the mode; other draws only when the reported mode differs, so the
/// monitor does not resync every second.
#[derive(Debug, Default)]
pub struct ModeSync {
    forced: bool,
}

impl ModeSync {
    /// Text mode was used (an entry started, a message shown): the next draw must set the mode.
    pub fn text_mode_used(&mut self) {
        self.forced = true;
    }

    /// Whether to set the mode before this draw; `current_matches` is whether the reported mode is ours.
    pub fn needs_set_mode(&mut self, current_matches: bool) -> bool {
        let forced = core::mem::take(&mut self.forced);
        forced || !current_matches
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: Rgb = Rgb(0, 0, 0);
    const WHITE: Rgb = Rgb(255, 255, 255);

    /// A 2x2 canvas with distinct pixels.
    fn two_by_two() -> Canvas {
        let mut c = Canvas::new(2, 2, BLACK);
        c.pixels.copy_from_slice(&[0x0011_2233, 0x0044_5566, 0x0077_8899, 0x00aa_bbcc]);
        c
    }

    #[test]
    fn pick_mode_keeps_a_large_enough_current_mode() {
        let offered = [(800, 600), (1024, 768), (1280, 800), (1920, 1080), (2560, 1440)];
        assert_eq!(pick_mode((1280, 800), &offered), None);
        assert_eq!(pick_mode((1024, 768), &offered), None);
        // Bigger than 1920x1080 is kept too: the firmware chose it.
        assert_eq!(pick_mode((2560, 1440), &offered), None);
    }

    #[test]
    fn pick_mode_takes_the_largest_up_to_1080p() {
        let offered = [(640, 480), (1920, 1080), (1280, 1024), (2560, 1440), (800, 600)];
        assert_eq!(pick_mode((800, 600), &offered), Some(1));
        // 1024 wide but under 768 tall is too small.
        assert_eq!(pick_mode((1024, 600), &offered), Some(1));
        // Nothing better than the current mode: keep it.
        assert_eq!(pick_mode((800, 600), &[(640, 480), (800, 600)]), None);
        assert_eq!(pick_mode((800, 600), &[(2560, 1440)]), None);
        assert_eq!(pick_mode((640, 480), &[]), None);
        // Same area: the first offered wins.
        assert_eq!(pick_mode((640, 480), &[(1280, 720), (720, 1280), (1280, 720)]), Some(0));
    }

    #[test]
    fn mode_sync_forces_set_mode_once_after_text_mode() {
        let mut sync = ModeSync::default();
        // Just opened: the mode is ours; set it only if the screen says otherwise.
        assert!(!sync.needs_set_mode(true));
        assert!(sync.needs_set_mode(false));
        assert!(!sync.needs_set_mode(true));
        // After text mode the cached info may be stale: the first blit sets the mode
        // even when it looks unchanged, later ones do not.
        sync.text_mode_used();
        assert!(sync.needs_set_mode(true));
        assert!(!sync.needs_set_mode(true));
        assert!(!sync.needs_set_mode(true));
        sync.text_mode_used();
        assert!(sync.needs_set_mode(false));
        assert!(!sync.needs_set_mode(true));
    }

    #[test]
    fn pack_bgr_is_identity() {
        let c = two_by_two();
        let mut out = [0u32; 4];
        pack(&c, PixelOrder::Bgr, 2, &mut out);
        assert_eq!(out, [0x0011_2233, 0x0044_5566, 0x0077_8899, 0x00aa_bbcc]);
    }

    #[test]
    fn pack_rgb_swaps() {
        let c = two_by_two();
        let mut out = [0u32; 4];
        pack(&c, PixelOrder::Rgb, 2, &mut out);
        assert_eq!(out, [0x0033_2211, 0x0066_5544, 0x0099_8877, 0x00cc_bbaa]);
    }

    #[test]
    fn pack_stride_wider_than_width() {
        let c = two_by_two();
        let pad = 0xdead_beef;
        let mut out = [pad; 7];
        pack(&c, PixelOrder::Bgr, 3, &mut out);
        // Row 1 starts at index `stride`; the padding column and the tail stay as they were.
        assert_eq!(out, [0x0011_2233, 0x0044_5566, pad, 0x0077_8899, 0x00aa_bbcc, pad, pad]);
    }

    #[test]
    fn changed_rows_finds_runs() {
        let a = [1, 1, 2, 2, 3, 3, 4, 4, 5, 5];
        assert_eq!(changed_rows(Some(&a), &a, 2), Vec::<Range<usize>>::new());
        let mut b = a;
        b[0] = 9; // row 0
        b[5] = 9; // row 2
        b[6] = 9; // row 3
        b[9] = 9; // row 4
        assert_eq!(changed_rows(Some(&a), &b, 2), [0..1, 2..5]);
        b[3] = 9; // row 1 too: one run
        assert_eq!(changed_rows(Some(&a), &b, 2), [0..5]);
    }

    #[test]
    fn changed_rows_without_a_previous_frame_is_everything() {
        let a = [1u32; 6];
        assert_eq!(changed_rows(None, &a, 3), [0..2]);
        assert_eq!(changed_rows(Some(&a[..3]), &a, 3), [0..2], "another size");
        assert_eq!(changed_rows(None, &[], 3), Vec::<Range<usize>>::new());
        assert_eq!(changed_rows(None, &a, 0), Vec::<Range<usize>>::new());
    }

    #[test]
    fn pack_rows_copies_only_those_rows() {
        let c = two_by_two();
        let mut out = [7u32; 6];
        pack_rows(&c, PixelOrder::Bgr, 3, &mut out, 1..2);
        assert_eq!(out, [7, 7, 7, 0x0077_8899, 0x00aa_bbcc, 7]);
        pack_rows(&c, PixelOrder::Bgr, 3, &mut out, 1..99);
        assert_eq!(out, [7, 7, 7, 0x0077_8899, 0x00aa_bbcc, 7], "rows past the canvas are ignored");
    }

    #[test]
    fn pack_never_writes_past_the_output() {
        let c = two_by_two();
        // Room for the first row and half of the second: only whole rows are written.
        let mut out = [0u32; 3];
        pack(&c, PixelOrder::Bgr, 2, &mut out);
        assert_eq!(out, [0x0011_2233, 0x0044_5566, 0]);
        // A stride narrower than the width writes only `stride` pixels per row.
        let mut out = [0u32; 2];
        pack(&c, PixelOrder::Bgr, 1, &mut out);
        assert_eq!(out, [0x0011_2233, 0x0077_8899]);
        pack(&c, PixelOrder::Bgr, 0, &mut []);
    }

    #[test]
    fn fill_rect_clips() {
        let mut c = Canvas::new(10, 10, BLACK);
        c.fill_rect(PxRect { x: -3, y: 7, w: 6, h: 10 }, WHITE, 100);
        assert_eq!(c.get(0, 7), WHITE);
        assert_eq!(c.get(2, 9), WHITE);
        assert_eq!(c.get(3, 7), BLACK);
        assert_eq!(c.get(0, 6), BLACK);
        let before = c.pixels.clone();
        c.fill_rect(PxRect { x: 1, y: 1, w: -4, h: 3 }, WHITE, 100);
        c.fill_rect(PxRect { x: 1, y: 1, w: 3, h: -3 }, WHITE, 100);
        c.fill_rect(PxRect { x: 1, y: 1, w: 0, h: 0 }, WHITE, 100);
        c.fill_rect(PxRect { x: i32::MAX, y: i32::MIN, w: i32::MAX, h: i32::MAX }, WHITE, 100);
        c.fill_rect(PxRect { x: -5, y: -5, w: 3, h: 3 }, WHITE, 100);
        assert_eq!(c.pixels, before);
        // Huge rect only paints the canvas.
        c.fill_rect(PxRect { x: i32::MIN, y: i32::MIN, w: i32::MAX, h: i32::MAX }, WHITE, 100);
        assert_eq!(c.get(0, 0), BLACK, "i32::MIN + i32::MAX ends before the canvas");
        c.fill_rect(PxRect { x: -1, y: -1, w: i32::MAX, h: i32::MAX }, WHITE, 100);
        assert_eq!(c.get(9, 9), WHITE);
    }

    #[test]
    fn opacity_blend() {
        let mut c = Canvas::new(2, 1, BLACK);
        c.fill_rect(PxRect { x: 0, y: 0, w: 1, h: 1 }, WHITE, 50);
        let Rgb(r, g, b) = c.get(0, 0);
        assert!(r == 0x7f || r == 0x80, "{r:#x}");
        assert_eq!((r, g), (g, b));
        assert_eq!(c.get(1, 0), BLACK);
        c.fill_rect(PxRect { x: 1, y: 0, w: 1, h: 1 }, WHITE, 0);
        assert_eq!(c.get(1, 0), BLACK);
        c.fill_rect(PxRect { x: 1, y: 0, w: 1, h: 1 }, WHITE, 250);
        assert_eq!(c.get(1, 0), WHITE, "opacity above 100 counts as 100");
        c.blend(-1, 0, WHITE, 255);
        c.blend(0, 5, WHITE, 255);
        c.blend(i32::MAX, i32::MIN, WHITE, 255);
    }

    #[test]
    fn round_rect_corners() {
        let mut c = Canvas::new(40, 40, BLACK);
        c.fill_round_rect(PxRect { x: 5, y: 5, w: 30, h: 30 }, 10, WHITE, 100);
        assert_eq!(c.get(5, 5), BLACK, "corner pixel stays background");
        assert_eq!(c.get(20, 20), WHITE);
        assert_eq!(c.get(20, 5), WHITE, "straight edge is fully covered");
        assert_eq!(c.get(5, 20), WHITE);
        let partial = (5..15).flat_map(|y| (5..15).map(move |x| (x, y))).any(|(x, y)| {
            let Rgb(r, _, _) = c.get(x, y);
            r > 0 && r < 255
        });
        assert!(partial, "arc has anti-aliased pixels");
        // Symmetric corners.
        assert_eq!(c.get(5, 5), c.get(34, 5));
        assert_eq!(c.get(5, 5), c.get(5, 34));
        assert_eq!(c.get(7, 6), c.get(32, 33));
    }

    #[test]
    fn round_rect_degenerate() {
        let mut c = Canvas::new(8, 8, BLACK);
        c.fill_round_rect(PxRect { x: 0, y: 0, w: 8, h: 8 }, 0, WHITE, 100);
        assert_eq!(c.get(0, 0), WHITE);
        // Radius larger than the rect clamps to a pill / circle without panicking.
        c.fill_round_rect(PxRect { x: 0, y: 0, w: 4, h: 2 }, u16::MAX, BLACK, 100);
        c.fill_round_rect(PxRect { x: 0, y: 0, w: -4, h: 2 }, 5, BLACK, 100);
        c.fill_round_rect(PxRect { x: -100, y: -100, w: 1000, h: 1000 }, 50, BLACK, 100);
    }

    /// A canvas whose pixels all differ, so a wrong blend anywhere shows.
    fn noisy(w: u32, h: u32) -> Canvas {
        let mut c = Canvas::new(w, h, BLACK);
        for (i, p) in c.pixels.iter_mut().enumerate() {
            *p = (i as u32).wrapping_mul(2_654_435_761) & 0x00ff_ffff;
        }
        c
    }

    /// `fill_rect` as one `blend` per pixel: the reference for the fast paths.
    fn slow_fill_rect(c: &mut Canvas, r: PxRect, col: Rgb, opacity: u8) {
        let Some((x0, x1, y0, y1)) = c.clip(r) else { return };
        let a = opacity_to_alpha(opacity);
        for y in y0..y1 {
            for x in x0..x1 {
                c.blend(x, y, col, a);
            }
        }
    }

    /// `fill_round_rect` computing every pixel's coverage with `sqrt`: the reference for the fast paths.
    fn slow_round_rect(c: &mut Canvas, r: PxRect, radius: u16, col: Rgb, opacity: u8) {
        let Some((x0, x1, y0, y1)) = c.clip(r) else { return };
        let a = opacity_to_alpha(opacity) as f32;
        let rad = (radius as i32).min(r.w / 2).min(r.h / 2);
        if rad <= 0 {
            return slow_fill_rect(c, r, col, opacity);
        }
        let rf = rad as f32;
        let (left, right) = (rad as f32, (r.w - rad) as f32);
        let (top, bottom) = (rad as f32, (r.h - rad) as f32);
        for y in y0..y1 {
            for x in x0..x1 {
                let px = (x as i64 - r.x as i64) as f32 + 0.5;
                let py = (y as i64 - r.y as i64) as f32 + 0.5;
                let cx = if px < left { left } else if px > right { right } else { px };
                let cy = if py < top { top } else if py > bottom { bottom } else { py };
                let (dx, dy) = (px - cx, py - cy);
                let cov = if dx == 0.0 && dy == 0.0 { 1.0 } else { (rf - sqrt_newton24(dx * dx + dy * dy) + 0.5).clamp(0.0, 1.0) };
                c.blend(x, y, col, (a * cov + 0.5) as u8);
            }
        }
    }

    #[test]
    fn fast_paths_match_slow_path() {
        let col = Rgb(200, 90, 30);
        let rects = [
            PxRect { x: 3, y: 2, w: 30, h: 20 },
            PxRect { x: -7, y: -5, w: 25, h: 17 },
            PxRect { x: 20, y: 10, w: 40, h: 40 },
            PxRect { x: 0, y: 0, w: 48, h: 36 },
            PxRect { x: 5, y: 5, w: 1, h: 9 },
            PxRect { x: 5, y: 5, w: 13, h: 2 },
        ];
        for r in rects {
            for opacity in [0, 1, 37, 50, 99, 100, 120] {
                let (mut fast, mut slow) = (noisy(48, 36), noisy(48, 36));
                fast.fill_rect(r, col, opacity);
                slow_fill_rect(&mut slow, r, col, opacity);
                assert!(fast.pixels == slow.pixels, "fill_rect {r:?} opacity {opacity}");
                for radius in [0, 1, 2, 3, 5, 8, 12, 50, u16::MAX] {
                    let (mut fast, mut slow) = (noisy(48, 36), noisy(48, 36));
                    fast.fill_round_rect(r, radius, col, opacity);
                    slow_round_rect(&mut slow, r, radius, col, opacity);
                    assert!(fast.pixels == slow.pixels, "fill_round_rect {r:?} radius {radius} opacity {opacity}");
                }
            }
        }
    }

    /// The square root as it was first written (24 Newton steps), the reference for [`sqrt`].
    fn sqrt_newton24(x: f32) -> f32 {
        if !(x > 0.0) {
            return 0.0;
        }
        let mut g = if x > 1.0 { x / 2.0 } else { 1.0 };
        for _ in 0..24 {
            g = 0.5 * (g + x / g);
        }
        g
    }

    /// `sqrt` gives bit for bit what 24 Newton steps give: for every squared distance a rounded
    /// corner can ask for (dx and dy are whole or half pixels; radii up to 2048 px), and for a wide
    /// sweep of all other floats.
    #[test]
    fn sqrt_matches_24_newton_steps() {
        for a in 0..=4096u32 {
            for b in 0..=a {
                let x = (a * a + b * b) as f32 / 4.0;
                assert_eq!(sqrt(x).to_bits(), sqrt_newton24(x).to_bits(), "({a}/2)^2 + ({b}/2)^2");
            }
        }
        let mut bits = 0u32;
        while bits < 0x7f80_0000 {
            let x = f32::from_bits(bits);
            assert_eq!(sqrt(x).to_bits(), sqrt_newton24(x).to_bits(), "{x:e}");
            bits += 997;
        }
        for x in [0.0, -0.0, -1.0, f32::NAN, f32::MIN_POSITIVE, f32::MAX, 1.0, 2.0] {
            assert_eq!(sqrt(x).to_bits(), sqrt_newton24(x).to_bits(), "{x:e}");
        }
        // Never asked for (distances are finite); both are NaN, whose sign Rust does not promise.
        assert!(sqrt(f32::INFINITY).is_nan() && sqrt_newton24(f32::INFINITY).is_nan());
    }

    /// The coverage shortcuts in `fill_round_rect` assume `sqrt` is within a pixel of the true root
    /// for every distance a corner gives (up to sqrt(2) times the largest radius, u16::MAX).
    #[test]
    fn sqrt_is_close_enough_for_corners() {
        let mut x = 0.25f32;
        while x < 2.0 * 65536.0 * 65536.0 {
            let err = (sqrt(x) as f64 - (x as f64).sqrt()).abs();
            assert!(err < 0.01, "{x:e}: {err}");
            x *= 1.0001;
        }
    }

    /// Big rounded corners, clipped and not, against the per-pixel reference.
    #[test]
    fn big_round_rects_match_slow_path() {
        let col = Rgb(10, 200, 120);
        for (r, radius) in [
            (PxRect { x: 4, y: 3, w: 300, h: 220 }, 300),
            (PxRect { x: -50, y: -20, w: 400, h: 260 }, 90),
            (PxRect { x: 10, y: 10, w: 251, h: 199 }, 77),
            (PxRect { x: 0, y: 0, w: 320, h: 240 }, 1000),
        ] {
            for opacity in [100, 63, 1] {
                let (mut fast, mut slow) = (noisy(320, 240), noisy(320, 240));
                fast.fill_round_rect(r, radius, col, opacity);
                slow_round_rect(&mut slow, r, radius, col, opacity);
                assert!(fast.pixels == slow.pixels, "{r:?} radius {radius} opacity {opacity}");
            }
        }
    }

    #[test]
    fn clip_limits_drawing() {
        let mut c = Canvas::new(20, 20, BLACK);
        c.set_clip(Some(PxRect { x: 5, y: 6, w: 4, h: 3 }));
        c.fill_rect(PxRect { x: 0, y: 0, w: 20, h: 20 }, WHITE, 100);
        let painted: Vec<(u32, u32)> =
            (0..20).flat_map(|y| (0..20).map(move |x| (x, y))).filter(|&(x, y)| c.get(x, y) != BLACK).collect();
        let want: Vec<(u32, u32)> = (6..9).flat_map(|y| (5..9).map(move |x| (x, y))).collect();
        assert_eq!(painted, want);
        // Every drawing call respects the clip.
        let mut c = Canvas::new(20, 20, BLACK);
        c.set_clip(Some(PxRect { x: 5, y: 6, w: 4, h: 3 }));
        c.fill_rect(PxRect { x: 0, y: 0, w: 20, h: 20 }, WHITE, 40);
        c.fill_round_rect(PxRect { x: 0, y: 0, w: 20, h: 20 }, 4, WHITE, 100);
        c.fill_round_rect(PxRect { x: 0, y: 0, w: 20, h: 20 }, 4, WHITE, 60);
        c.blend(0, 0, WHITE, 255);
        c.blend(9, 6, WHITE, 255);
        c.blend(5, 9, WHITE, 255);
        assert!((0..20).all(|y| (0..20).all(|x| (5..9).contains(&x) && (6..9).contains(&y) || c.get(x, y) == BLACK)));
        c.blend(8, 8, Rgb(1, 2, 3), 255);
        assert_eq!(c.get(8, 8), Rgb(1, 2, 3));
        // A clip outside the canvas, or empty, draws nothing; None removes the clip.
        for clip in [PxRect { x: 30, y: 0, w: 5, h: 5 }, PxRect { x: 2, y: 2, w: 0, h: 5 }, PxRect { x: i32::MAX, y: i32::MAX, w: i32::MAX, h: 1 }] {
            let mut c = Canvas::new(20, 20, BLACK);
            c.set_clip(Some(clip));
            c.fill_rect(PxRect { x: 0, y: 0, w: 20, h: 20 }, WHITE, 100);
            c.fill_round_rect(PxRect { x: 0, y: 0, w: 20, h: 20 }, 3, WHITE, 50);
            c.blend(2, 2, WHITE, 255);
            assert!(c.pixels.iter().all(|&p| p == 0), "{clip:?}");
            c.set_clip(None);
            c.fill_rect(PxRect { x: 0, y: 0, w: 20, h: 20 }, WHITE, 100);
            assert!(c.pixels.iter().all(|&p| p == 0xffffff));
        }
    }

    #[test]
    fn empty_canvas() {
        let mut c = Canvas::new(0, 0, BLACK);
        c.fill_rect(PxRect { x: 0, y: 0, w: 5, h: 5 }, WHITE, 100);
        c.fill_round_rect(PxRect { x: 0, y: 0, w: 5, h: 5 }, 2, WHITE, 100);
        c.blend(0, 0, WHITE, 255);
        assert_eq!(c.get(0, 0), BLACK);
    }

    #[test]
    fn alpha_fills_match_opacity_fills() {
        for op in [0u8, 1, 37, 50, 99, 100] {
            let (mut a, mut b) = (noisy(40, 30), noisy(40, 30));
            let r = PxRect { x: 3, y: 2, w: 30, h: 21 };
            a.fill_round_rect(r, 7, Rgb(10, 200, 30), op);
            b.fill_round_rect_alpha(r, 7, Rgb(10, 200, 30), opacity_to_alpha(op));
            assert!(a.pixels == b.pixels, "{op}");
            a.fill_rect(r, Rgb(1, 2, 3), op);
            b.fill_rect_alpha(r, Rgb(1, 2, 3), opacity_to_alpha(op));
            assert!(a.pixels == b.pixels, "{op}");
        }
    }

    #[test]
    fn stroke_draws_a_border_only() {
        for radius in [0u16, 3, 8, 100] {
            let mut c = Canvas::new(40, 30, BLACK);
            let r = PxRect { x: 5, y: 5, w: 30, h: 20 };
            c.stroke_round_rect(r, radius, 2, WHITE, 255);
            // Middle of each side is fully painted 2 px deep, the inside not at all.
            for (x, y) in [(20, 5), (20, 6), (20, 24), (20, 23), (5, 15), (6, 15), (34, 15), (33, 15)] {
                // A pill (radius 100) is round even at the middle of its short sides.
                assert!(c.get(x, y).0 >= 240, "radius {radius} ({x}, {y})");
            }
            for (x, y) in [(20, 7), (20, 22), (7, 15), (32, 15), (20, 15), (4, 15), (20, 4)] {
                assert!(c.get(x, y).0 <= 16, "radius {radius} ({x}, {y})");
            }
            assert!((0..30).all(|y| (0..40).all(|x| inside(r, x, y) || c.get(x, y) == BLACK)));
            if radius >= 3 {
                assert_eq!(c.get(5, 5), BLACK, "rounded corner left out");
            }
        }
        // Wider than half the rect fills it; empty or clipped-away strokes do nothing.
        let mut c = Canvas::new(10, 10, BLACK);
        c.stroke_round_rect(PxRect { x: 0, y: 0, w: 6, h: 6 }, 0, 3, WHITE, 255);
        assert_eq!(c.get(2, 2), WHITE);
        c.stroke_round_rect(PxRect { x: 0, y: 0, w: 0, h: 6 }, 0, 1, WHITE, 255);
        c.stroke_round_rect(PxRect { x: i32::MAX - 5, y: i32::MIN, w: i32::MAX, h: i32::MAX }, u16::MAX, 2, WHITE, 255);
        let mut big = Canvas::new(20, 20, BLACK);
        big.stroke_round_rect(PxRect { x: -100_000, y: -100_000, w: 200_000, h: 200_000 }, u16::MAX, 2, WHITE, 255);
    }

    fn inside(r: PxRect, x: u32, y: u32) -> bool {
        let (x, y) = (x as i32, y as i32);
        x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
    }

    #[test]
    fn intersect_rects() {
        let a = PxRect { x: 0, y: 0, w: 10, h: 10 };
        assert_eq!(a.intersect(PxRect { x: 5, y: -5, w: 10, h: 10 }), PxRect { x: 5, y: 0, w: 5, h: 5 });
        let none = a.intersect(PxRect { x: 20, y: 0, w: 5, h: 5 });
        assert!(none.w <= 0 || none.h <= 0);
        let huge = PxRect { x: i32::MIN, y: i32::MIN, w: i32::MAX, h: i32::MAX };
        assert_eq!(huge.intersect(PxRect { x: i32::MAX, y: 0, w: i32::MAX, h: 1 }).w, 0);
    }
}
