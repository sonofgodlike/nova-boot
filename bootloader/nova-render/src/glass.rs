//! Frosted glass: what is already on the canvas under a rounded rect is blurred, then a fill, a
//! tint, a shine along the top and a thin border go over it. Integer maths only in the per-pixel
//! loops (floats are done in software on UEFI), and the blur is done at half resolution.

use crate::anim::ONE;
use crate::canvas::{opacity_to_alpha, Canvas, PxRect, RoundMask};
use crate::theme::{Box_, Glass, Rgb, MAX_BLUR};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

/// Largest corner radius the integer coverage table is made for.
const MAX_RADIUS: i32 = 512;
/// Light at the very top of the glass at shine strength 100, 0-255.
const SHINE_PEAK: u32 = 140;

/// `a` (0-255) faded by `f` (0-255).
fn fade(a: u8, f: u8) -> u8 {
    ((a as u32 * f as u32 + 127) / 255) as u8
}

fn mix(src: u32, dst: u32, a: u32) -> u32 {
    (src * a + dst * (255 - a) + 127) / 255
}

/// `c` over the packed pixel `d` with `alpha` 0-255.
fn blend(d: u32, c: Rgb, alpha: u32) -> u32 {
    mix(c.0 as u32, (d >> 16) & 255, alpha) << 16 | mix(c.1 as u32, (d >> 8) & 255, alpha) << 8 | mix(c.2 as u32, d & 255, alpha)
}

fn isqrt(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let mut x = 1u64 << ((64 - n.leading_zeros() + 1) / 2);
    loop {
        let y = (x + n / x) / 2;
        if y >= x {
            return x;
        }
        x = y;
    }
}

/// Most corner tables kept (one per distinct corner radius in use).
const MAX_QUADS: usize = 12;
/// Most rounded rect masks kept (the panel, the highlight, the buttons).
const MAX_MASKS: usize = 24;

/// What glass draws keep between frames, so nothing is worked out or allocated again for the same
/// sizes: the corner tables by radius, and the blur's planes and row buffers. Lives in the
/// [`Canvas`] being drawn on; a copy of a canvas starts with an empty one.
#[derive(Default)]
pub struct GlassCache {
    quads: Vec<(i32, Arc<[u8]>)>,
    planes: [Vec<u8>; 3],
    tmp: Vec<u8>,
    sums: Vec<u32>,
    acc: Vec<u32>,
    cols: Vec<(u32, u32, u32)>,
    vrow: Vec<u64>,
    /// Rounded rect masks of the last few rects drawn, by rect and radius.
    masks: Vec<(PxRect, u16, RoundMask)>,
}

impl Clone for GlassCache {
    fn clone(&self) -> GlassCache {
        GlassCache::default()
    }
}

impl GlassCache {
    /// The mask of `r` with `radius` for `out`'s current size and clip, kept for the next draw.
    fn mask(&mut self, out: &Canvas, r: PxRect, radius: u16) -> &RoundMask {
        let found = self.masks.iter().position(|(mr, mrad, m)| *mr == r && *mrad == radius && m.fits(out));
        let i = found.unwrap_or_else(|| {
            let stale = self.masks.iter().position(|(mr, mrad, _)| *mr == r && *mrad == radius);
            let m = (r, radius, RoundMask::new(out, r, radius));
            match stale {
                Some(i) => self.masks[i] = m,
                None => {
                    if self.masks.len() >= MAX_MASKS {
                        self.masks.remove(0);
                    }
                    self.masks.push(m);
                }
            }
            stale.unwrap_or(self.masks.len() - 1)
        });
        &self.masks[i].2
    }
}

/// The coverage table of one corner square, `rad` x `rad`.
fn make_quad(rad: i32) -> Arc<[u8]> {
    let mut quad = vec![255u8; (rad * rad) as usize];
    // Sixteenth pixels: the pixel centre is 8 in, the circle's centre `rad * 16` in.
    let r16 = (rad * 16) as i64;
    for y in 0..rad {
        for x in 0..rad {
            let (dx, dy) = (r16 - (x * 16 + 8) as i64, r16 - (y * 16 + 8) as i64);
            let d2 = (dx * dx + dy * dy) as u64;
            let inner = (r16 - 8).max(0) as u64;
            let outer = (r16 + 8) as u64;
            quad[(y * rad + x) as usize] = if d2 <= inner * inner {
                255
            } else if d2 >= outer * outer {
                0
            } else {
                let d = isqrt(d2) as i64;
                ((r16 - d + 8).clamp(0, 16) * 255 / 16) as u8
            };
        }
    }
    quad.into()
}

/// How much of each pixel of a rounded rect is covered (0-255), worked out with integers: a table
/// for one corner, the rest is full or empty.
struct Shape {
    w: i32,
    h: i32,
    rad: i32,
    /// Coverage of the top left corner square, `rad` x `rad`.
    quad: Arc<[u8]>,
}

impl Shape {
    fn rad_of(w: i32, h: i32, radius: u16) -> i32 {
        (radius as i32).min(w / 2).min(h / 2).clamp(0, MAX_RADIUS)
    }

    #[cfg(test)]
    fn new(w: i32, h: i32, radius: u16) -> Shape {
        let rad = Shape::rad_of(w, h, radius);
        Shape { w, h, rad, quad: make_quad(rad) }
    }

    /// As `new`, with the corner table taken from (or kept in) `cache`.
    fn cached(cache: &mut GlassCache, w: i32, h: i32, radius: u16) -> Shape {
        let rad = Shape::rad_of(w, h, radius);
        let quad = match cache.quads.iter().position(|(r, _)| *r == rad) {
            Some(i) => cache.quads[i].1.clone(),
            None => {
                if cache.quads.len() >= MAX_QUADS {
                    cache.quads.remove(0);
                }
                let q = make_quad(rad);
                cache.quads.push((rad, q.clone()));
                q
            }
        };
        Shape { w, h, rad, quad }
    }

    /// Coverage of the pixel `(x, y)` counted from the rect's top left; 0 outside it.
    fn cov(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return 0;
        }
        let dx = if x < self.rad { x } else if x >= self.w - self.rad { self.w - 1 - x } else { return 255 };
        let dy = if y < self.rad { y } else if y >= self.h - self.rad { self.h - 1 - y } else { return 255 };
        self.quad[(dy * self.rad + dx) as usize]
    }
}

/// One horizontal box blur of `w` x `h` bytes, window `2 * rad + 1` with the edge pixels repeated.
fn box_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, rad: usize) {
    let d = 2 * rad as u32 + 1;
    let recip = 65536u32.div_ceil(d);
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut dst[y * w..(y + 1) * w];
        let mut sum = 0u32;
        for j in 0..=2 * rad {
            sum += row[j.saturating_sub(rad).min(w - 1)] as u32;
        }
        for x in 0..w {
            out[x] = ((sum * recip) >> 16).min(255) as u8;
            sum = sum + row[(x + rad + 1).min(w - 1)] as u32 - row[x.saturating_sub(rad)] as u32;
        }
    }
}

/// The same down the columns, a whole row at a time.
fn box_v(src: &[u8], dst: &mut [u8], sums: &mut Vec<u32>, w: usize, h: usize, rad: usize) {
    let d = 2 * rad as u32 + 1;
    let recip = 65536u32.div_ceil(d);
    sums.clear();
    sums.resize(w, 0);
    for j in 0..=2 * rad {
        let row = &src[j.saturating_sub(rad).min(h - 1) * w..][..w];
        for (s, &p) in sums.iter_mut().zip(row) {
            *s += p as u32;
        }
    }
    for y in 0..h {
        let out = &mut dst[y * w..(y + 1) * w];
        let (add, sub) = (&src[(y + rad + 1).min(h - 1) * w..][..w], &src[y.saturating_sub(rad) * w..][..w]);
        for x in 0..w {
            out[x] = ((sums[x] * recip) >> 16).min(255) as u8;
            sums[x] = sums[x] + add[x] as u32 - sub[x] as u32;
        }
    }
}

/// Three box blurs of one plane make a close match for a gaussian.
fn blur_plane(plane: &mut [u8], tmp: &mut [u8], sums: &mut Vec<u32>, w: usize, h: usize, rad: usize) {
    for _ in 0..3 {
        box_h(plane, tmp, w, h, rad);
        box_v(tmp, plane, sums, w, h, rad);
    }
}

/// Replaces the pixels of `x0..x1` x `y0..y1` under the shape by their blur, `a` 0-255 of the way
/// (and edge pixels by their coverage). The blur is done on planes shrunk by 2 (small blur) or 4
/// (blur of 16 or more), so its cost hardly grows with the radius; the planes live in `cache`.
#[allow(clippy::too_many_arguments)]
fn blur_under(out: &mut Canvas, cache: &mut GlassCache, (x0, x1, y0, y1): (i32, i32, i32, i32), origin: (i32, i32), shape: &Shape, blur: u8, a: u8) {
    let (rw, rh) = ((x1 - x0) as usize, (y1 - y0) as usize);
    // The shrink factor and its log2.
    let (f, lf) = if blur >= 16 { (4usize, 2u32) } else { (2, 1) };
    let (hw, hh) = (rw.div_ceil(f), rh.div_ceil(f));
    let stride = out.width as usize;
    let GlassCache { planes, tmp, sums, acc, cols, vrow, .. } = cache;
    for plane in planes.iter_mut() {
        plane.clear();
        plane.resize(hw * hh, 0);
    }
    tmp.clear();
    tmp.resize(hw * hh, 0);
    // Each small pixel is the average of up to f x f screen pixels (edge pixels repeated). Red
    // and blue are summed together in one word, green on its own.
    let sh = 2 * lf;
    acc.clear();
    acc.resize(2 * hw, 0);
    for hy in 0..hh {
        acc.iter_mut().for_each(|v| *v = 0);
        for dy in 0..f {
            let ry = (y0 as usize + hy * f + dy).min(y1 as usize - 1);
            let row = &out.pixels[ry * stride + x0 as usize..ry * stride + x1 as usize];
            let full = rw / f;
            for (hx, chunk) in row.chunks_exact(f).enumerate() {
                let (mut rb, mut g) = (0u32, 0u32);
                for &p in chunk {
                    rb += p & 0x00ff_00ff;
                    g += p & 0x0000_ff00;
                }
                acc[2 * hx] += rb;
                acc[2 * hx + 1] += g;
            }
            if full < hw {
                let tail = &row[full * f..];
                let last = row[rw - 1];
                let (mut rb, mut g) = (0u32, 0u32);
                for k in 0..f {
                    let p = tail.get(k).copied().unwrap_or(last);
                    rb += p & 0x00ff_00ff;
                    g += p & 0x0000_ff00;
                }
                acc[2 * full] += rb;
                acc[2 * full + 1] += g;
            }
        }
        for hx in 0..hw {
            let (rb, g) = (acc[2 * hx], acc[2 * hx + 1]);
            planes[0][hy * hw + hx] = ((rb >> 16) >> sh) as u8;
            planes[1][hy * hw + hx] = ((g >> 8) >> sh) as u8;
            planes[2][hy * hw + hx] = ((rb & 0xffff) >> sh) as u8;
        }
    }
    let rad = (blur.min(MAX_BLUR) as usize).div_ceil(f).max(1);
    for plane in planes.iter_mut() {
        blur_plane(plane, tmp, sums, hw, hh, rad);
    }
    // Where each screen column falls between two small ones (weights in 1/2f).
    let f2 = 2 * f as i32;
    cols.clear();
    cols.extend((0..rw as i32).map(|x| {
        let s = 2 * x + 1 - f as i32;
        let (i, fr) = (s.div_euclid(f2), s.rem_euclid(f2));
        ((i.max(0) as usize).min(hw - 1) as u32, ((i + 1).max(0) as usize).min(hw - 1) as u32, fr as u32)
    }));
    let (wsum, wsh) = (f2 as u64, 2 * (lf + 1));
    // Three channels packed in one word, 21 bits each: sums of up to 255 * (2f)^2 fit one lane.
    let half = (1u64 << wsh) / 2;
    let half3 = half | half << 21 | half << 42;
    vrow.clear();
    vrow.resize(hw, 0);
    for y in y0..y1 {
        let s = 2 * (y - y0) + 1 - f as i32;
        let (i, fy) = (s.div_euclid(f2), s.rem_euclid(f2) as u64);
        let (ra, rb) = (((i.max(0) as usize).min(hh - 1)) * hw, (((i + 1).max(0) as usize).min(hh - 1)) * hw);
        // The two rows blended vertically, in units of 1/2f.
        let pack = |at: usize, k: usize| planes[0][at + k] as u64 | (planes[1][at + k] as u64) << 21 | (planes[2][at + k] as u64) << 42;
        for (k, v) in vrow.iter_mut().enumerate() {
            *v = pack(ra, k) * (wsum - fy) + pack(rb, k) * fy;
        }
        let ly = y - origin.1;
        let flat = ly >= shape.rad && ly < shape.h - shape.rad;
        let row = &mut out.pixels[y as usize * stride + x0 as usize..y as usize * stride + x1 as usize];
        for (k, (&(ia, ib, fx), px)) in cols.iter().zip(row.iter_mut()).enumerate() {
            let cov = if flat { 255 } else { shape.cov(x0 + k as i32 - origin.0, ly) as u32 };
            if cov == 0 {
                continue;
            }
            let alpha = if a == 255 { cov } else { (cov * a as u32 + 127) / 255 };
            let v = (vrow[ia as usize] * (wsum - fx as u64) + vrow[ib as usize] * fx as u64 + half3) >> wsh;
            let blurred = ((v & 255) << 16 | ((v >> 21) & 255) << 8 | ((v >> 42) & 255)) as u32;
            *px = if alpha == 255 { blurred } else { mix_px(*px, blurred, alpha) };
        }
    }
}

/// Packed pixels `src` over `dst` with `alpha` 0-255.
fn mix_px(dst: u32, src: u32, alpha: u32) -> u32 {
    mix((src >> 16) & 255, (dst >> 16) & 255, alpha) << 16 | mix((src >> 8) & 255, (dst >> 8) & 255, alpha) << 8 | mix(src & 255, dst & 255, alpha)
}

/// Frosted glass over what is already in `out`, inside `r` with corner `radius`, as `fill` and
/// `g` describe it, everything faded by `a` 0-255 (255 = as set). Respects the canvas's clip
/// rect. With no blur, tint, shine or border this draws exactly the plain `fill` box.
pub fn draw_glass(out: &mut Canvas, r: PxRect, radius: u16, fill: &Box_, g: &Glass, a: u8) {
    if a == 0 {
        return;
    }
    let mut cache = core::mem::take(&mut out.glass);
    draw_glass_cached(out, &mut cache, r, radius, fill, g, a);
    out.glass = cache;
}

fn draw_glass_cached(out: &mut Canvas, cache: &mut GlassCache, r: PxRect, radius: u16, fill: &Box_, g: &Glass, a: u8) {
    let Some((x0, x1, y0, y1)) = out.clip(r) else { return };
    let blur = g.blur.min(MAX_BLUR);
    let shine = g.shine.min(100) as u32;
    let border = fade(opacity_to_alpha(g.border_opacity), a);
    let origin = (r.x, r.y);
    let shape = (blur > 0 || shine > 0 || border > 0).then(|| Shape::cached(cache, r.w, r.h, radius));
    if let (Some(shape), true) = (&shape, blur > 0) {
        blur_under(out, cache, (x0, x1, y0, y1), origin, shape, blur, a);
    }
    let mask = cache.mask(out, r, radius);
    out.fill_mask(mask, fill.color, fade(opacity_to_alpha(fill.opacity), a));
    out.fill_mask(mask, g.tint, fade(opacity_to_alpha(g.tint_opacity), a));
    let Some(shape) = shape else { return };
    let stride = out.width as usize;
    // Shine: white, strongest at the top edge, gone a third of the way down.
    let third = r.h / 3;
    if shine > 0 && third > 0 {
        let peak = shine * SHINE_PEAK / 100;
        for y in y0..y1.min(origin.1.saturating_add(third)) {
            let ly = y - origin.1;
            let line = peak * (third - ly) as u32 / third as u32;
            let line = (line * a as u32 + 127) / 255;
            let row = &mut out.pixels[y as usize * stride..(y as usize + 1) * stride];
            // Where the row is fully inside the shape every pixel gets the same alpha: one table
            // of results per row instead of a blend per pixel.
            let (fa, fb) = if ly >= shape.rad && ly < shape.h - shape.rad { ((origin.0 + shape.rad).clamp(x0, x1), (origin.0 + shape.w - shape.rad).clamp(x0, x1)) } else { (x1, x1) };
            for x in (x0..fa).chain(fb..x1) {
                let alpha = (shape.cov(x - origin.0, ly) as u32 * line + 127) / 255;
                if alpha > 0 {
                    let px = &mut row[x as usize];
                    *px = blend(*px, Rgb(255, 255, 255), alpha);
                }
            }
            if fa < fb && line > 0 {
                let mut lut = [0u32; 256];
                for (d, v) in lut.iter_mut().enumerate() {
                    *v = mix(255, d as u32, line);
                }
                for px in &mut row[fa as usize..fb as usize] {
                    *px = lut[(*px >> 16) as usize & 255] << 16 | lut[(*px >> 8) as usize & 255] << 8 | lut[*px as usize & 255];
                }
            }
        }
    }
    // Border: one pixel just inside the edge.
    if border > 0 {
        let inner = Shape::cached(cache, r.w - 2, r.h - 2, radius.saturating_sub(1));
        let reach = shape.rad + 2;
        for y in y0..y1 {
            let ly = y - origin.1;
            // Top, bottom and corner rows are worked out along their whole width; between them
            // only the two edge columns.
            let full = ly < reach || ly >= r.h - reach;
            let edge = [0, r.w - 1];
            let mut put = |lx: i32| {
                let x = origin.0 + lx;
                if x < x0 || x >= x1 {
                    return;
                }
                let ring = (shape.cov(lx, ly) as u32 * (255 - inner.cov(lx - 1, ly - 1) as u32) + 127) / 255;
                let alpha = (ring * border as u32 + 127) / 255;
                if alpha > 0 {
                    let px = &mut out.pixels[y as usize * stride + x as usize];
                    *px = blend(*px, g.border, alpha);
                }
            };
            if full {
                for x in x0..x1 {
                    put(x - origin.0);
                }
            } else {
                edge.iter().for_each(|&lx| put(lx));
            }
        }
    }
}

/// A diagonal band of light crossing the rounded rect `r` once: `p` (Q12) 0 is before it, [`ONE`]
/// after, in between it crosses from left to right. `a` 0-255 is how bright.
pub fn draw_sweep(out: &mut Canvas, r: PxRect, radius: u16, p: i32, a: u8) {
    if a == 0 || p <= 0 || p >= ONE {
        return;
    }
    let Some((x0, x1, y0, y1)) = out.clip(r) else { return };
    let mut cache = core::mem::take(&mut out.glass);
    let shape = Shape::cached(&mut cache, r.w, r.h, radius);
    out.glass = cache;
    let band = (r.w / 5).clamp(16, 80);
    let lean = (r.h - 1) / 2;
    // The band's centre line in the unit of x at the bottom edge.
    let (from, to) = (-lean - band, r.w + band);
    let centre = from + ((to - from) as i64 * p as i64 / ONE as i64) as i32;
    let stride = out.width as usize;
    for y in y0..y1 {
        let ly = y - r.y;
        // Up the item the band leans to the right.
        let shift = (r.h - 1 - ly) / 2;
        let (lo, hi) = ((centre - band + shift - 1).max(x0 - r.x), (centre + band + shift + 1).min(x1 - r.x));
        for lx in lo..hi {
            let d = (lx - shift - centre).abs();
            if d >= band {
                continue;
            }
            let line = 120 * (band - d) as u32 / band as u32;
            let alpha = (shape.cov(lx, ly) as u32 * ((line * a as u32 + 127) / 255) + 127) / 255;
            if alpha > 0 {
                let px = &mut out.pixels[y as usize * stride + (r.x + lx) as usize];
                *px = blend(*px, Rgb(255, 255, 255), alpha);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glass(blur: u8, tint_opacity: u8, shine: u8, border_opacity: u8) -> Glass {
        Glass { blur, tint: Rgb(10, 20, 200), tint_opacity, shine, border: Rgb(255, 255, 255), border_opacity }
    }

    fn fill(opacity: u8) -> Box_ {
        Box_ { color: Rgb(200, 30, 60), opacity, radius: 12, padding: 0, glass: None }
    }

    fn stripes(w: u32, h: u32) -> Canvas {
        let mut c = Canvas::new(w, h, Rgb(0, 0, 0));
        for y in 0..h {
            for x in 0..w {
                c.pixels[(y * w + x) as usize] = if (x / 8 + y / 8) % 2 == 0 { 0x00f0_f0f0 } else { 0x0010_2030 };
            }
        }
        c
    }

    const R: PxRect = PxRect { x: 20, y: 15, w: 100, h: 60 };

    #[test]
    fn nothing_extra_is_the_plain_fill() {
        for a in [255u8, 200, 40] {
            let mut want = stripes(160, 100);
            let mut got = want.clone();
            let f = fill(70);
            want.fill_round_rect_alpha(R, 12, f.color, fade(opacity_to_alpha(70), a));
            draw_glass(&mut got, R, 12, &f, &glass(0, 0, 0, 0), a);
            assert!(want.pixels == got.pixels, "a = {a}");
        }
    }

    #[test]
    fn blur_keeps_flat_colour_flat() {
        for blur in [1u8, 7, 20, 64] {
            let mut c = Canvas::new(160, 100, Rgb(77, 130, 201));
            let before = c.pixels.clone();
            draw_glass(&mut c, R, 12, &fill(0), &glass(blur, 0, 0, 0), 255);
            assert!(c.pixels == before, "blur {blur}");
        }
    }

    #[test]
    fn blur_stays_inside_the_rounded_rect_and_smooths() {
        let mut c = stripes(160, 100);
        let before = c.pixels.clone();
        draw_glass(&mut c, R, 16, &fill(0), &glass(16, 0, 0, 0), 255);
        for y in 0..100i32 {
            for x in 0..160i32 {
                let inside = x >= R.x && x < R.x + R.w && y >= R.y && y < R.y + R.h;
                if !inside {
                    assert_eq!(c.pixels[(y * 160 + x) as usize], before[(y * 160 + x) as usize], "({x},{y})");
                }
            }
        }
        // The very corner of the rect is outside the rounded shape.
        assert_eq!(c.pixels[(R.y * 160 + R.x) as usize], before[(R.y * 160 + R.x) as usize]);
        // Inside, a stripe pattern is smoothed to a narrow range of greys.
        let spread = |px: &[u32]| {
            let v: Vec<i32> = (0..40).map(|i| ((px[45 * 160 + 50 + i] >> 16) & 255) as i32).collect();
            v.iter().max().unwrap() - v.iter().min().unwrap()
        };
        let (after, was) = (spread(&c.pixels), spread(&before));
        assert!(after < was / 3, "{after} vs {was}");
    }

    #[test]
    fn nothing_outside_the_rounded_rect_or_clip_changes() {
        // Odd sizes and offsets, so the half resolution planes do not line up with the rect.
        let cases = [
            (PxRect { x: 21, y: 13, w: 97, h: 61 }, 20u16, None),
            (PxRect { x: 5, y: 7, w: 51, h: 33 }, 40, None),
            (PxRect { x: 21, y: 13, w: 97, h: 61 }, 20, Some(PxRect { x: 31, y: 20, w: 45, h: 31 })),
        ];
        for (r, radius, clip) in cases {
            let mut c = stripes(160, 100);
            c.set_clip(clip);
            let before = c.pixels.clone();
            draw_glass(&mut c, r, radius, &fill(30), &glass(40, 20, 80, 70), 255);
            let area = clip.map_or(r, |k| r.intersect(k));
            let shape = Shape::new(r.w, r.h, radius);
            for y in 0..100i32 {
                for x in 0..160i32 {
                    let i = (y * 160 + x) as usize;
                    let in_area = x >= area.x && x < area.x + area.w && y >= area.y && y < area.y + area.h;
                    if !in_area || shape.cov(x - r.x, y - r.y) == 0 {
                        assert_eq!(c.pixels[i], before[i], "({x},{y}) in {r:?} clip {clip:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn upscale_is_smooth() {
        // A horizontal ramp stays a ramp: neighbouring pixels differ by at most a few levels.
        let mut c = Canvas::new(160, 100, Rgb(0, 0, 0));
        for y in 0..100 {
            for x in 0..160u32 {
                c.pixels[y * 160 + x as usize] = (x * 255 / 159) * 0x0001_0101;
            }
        }
        draw_glass(&mut c, R, 0, &fill(0), &glass(10, 0, 0, 0), 255);
        for x in (R.x + 12)..(R.x + R.w - 12) {
            let (a, b) = (c.get(x as u32, 40).0 as i32, c.get(x as u32 + 1, 40).0 as i32);
            assert!((b - a).abs() <= 3, "step at {x}: {a} -> {b}");
        }
    }

    #[test]
    fn blur_follows_the_fade() {
        let mut c = stripes(160, 100);
        let before = c.pixels.clone();
        draw_glass(&mut c, R, 12, &fill(50), &glass(20, 30, 50, 50), 0);
        assert!(c.pixels == before);
    }

    #[test]
    fn shine_lights_the_top_and_border_the_edge() {
        let mut base = Canvas::new(160, 100, Rgb(40, 40, 40));
        let f = fill(0);
        draw_glass(&mut base, R, 12, &f, &glass(0, 0, 0, 0), 255);
        let mut c = Canvas::new(160, 100, Rgb(40, 40, 40));
        draw_glass(&mut c, R, 12, &f, &glass(0, 0, 100, 0), 255);
        let (cx, top, mid, bottom) = (70u32, R.y as u32 + 1, R.y as u32 + 30, R.y as u32 + 58);
        assert!(c.get(cx, top).0 > c.get(cx, mid).0 + 20, "shine brightest at the top");
        assert_eq!(c.get(cx, bottom), base.get(cx, bottom), "no shine in the lower two thirds");
        assert_eq!(c.get(R.x as u32, R.y as u32), Rgb(40, 40, 40), "corner stays round");
        let mut b = Canvas::new(160, 100, Rgb(40, 40, 40));
        draw_glass(&mut b, R, 12, &f, &glass(0, 0, 0, 100), 255);
        assert_eq!(b.get(cx, R.y as u32), Rgb(255, 255, 255));
        assert_eq!(b.get(cx, R.y as u32 + 1), Rgb(40, 40, 40));
        assert_eq!(b.get(R.x as u32, R.y as u32 + 30), Rgb(255, 255, 255));
        assert_eq!(b.get(R.x as u32 + 1, R.y as u32 + 30), Rgb(40, 40, 40));
        assert_eq!(b.get((R.x + R.w - 1) as u32, R.y as u32 + 30), Rgb(255, 255, 255));
        assert_eq!(b.get(cx, (R.y + R.h - 1) as u32), Rgb(255, 255, 255));
        assert_eq!(b.get(R.x as u32, R.y as u32), Rgb(40, 40, 40));
    }

    #[test]
    fn respects_the_clip_rect_and_odd_sizes() {
        let mut c = stripes(160, 100);
        c.set_clip(Some(PxRect { x: 40, y: 30, w: 30, h: 20 }));
        let before = c.pixels.clone();
        draw_glass(&mut c, R, 12, &fill(60), &glass(30, 20, 60, 60), 255);
        for y in 0..100i32 {
            for x in 0..160i32 {
                if !(x >= 40 && x < 70 && y >= 30 && y < 50) {
                    assert_eq!(c.pixels[(y * 160 + x) as usize], before[(y * 160 + x) as usize]);
                }
            }
        }
        // Degenerate and off-canvas rects do nothing and do not panic.
        let mut c = stripes(50, 40);
        for r in [PxRect { x: 0, y: 0, w: 0, h: 5 }, PxRect { x: -500, y: -500, w: 20, h: 20 }, PxRect { x: 49, y: 39, w: 1, h: 1 }, PxRect { x: -10, y: -10, w: 1000, h: 1000 }, PxRect { x: 3, y: 3, w: 3, h: 2 }] {
            draw_glass(&mut c, r, 9999, &fill(60), &glass(255, 20, 100, 100), 255);
            draw_sweep(&mut c, r, 9999, ONE / 2, 255);
        }
    }

    #[test]
    fn sweep_lights_a_band_once() {
        let r = PxRect { x: 10, y: 10, w: 120, h: 30 };
        let blank = Canvas::new(150, 60, Rgb(20, 20, 20));
        let lit = |p: i32| {
            let mut c = blank.clone();
            draw_sweep(&mut c, r, 8, p, 255);
            c.pixels.iter().filter(|&&v| v != blank.pixels[0]).count()
        };
        assert_eq!((lit(0), lit(ONE)), (0, 0));
        assert!(lit(ONE / 2) > 100);
    }

    #[test]
    fn big_blur_upscale_is_smooth() {
        // Shrunk by 4 (blur 16 and over): a ramp is still a ramp.
        let mut c = Canvas::new(200, 100, Rgb(0, 0, 0));
        for y in 0..100 {
            for x in 0..200u32 {
                c.pixels[y * 200 + x as usize] = (x * 255 / 199) * 0x0001_0101;
            }
        }
        let r = PxRect { x: 10, y: 10, w: 177, h: 79 };
        draw_glass(&mut c, r, 0, &fill(0), &glass(40, 0, 0, 0), 255);
        for x in (r.x + 20)..(r.x + r.w - 20) {
            let (a, b) = (c.get(x as u32, 50).0 as i32, c.get(x as u32 + 1, 50).0 as i32);
            assert!((b - a).abs() <= 3, "step at {x}: {a} -> {b}");
        }
    }

    #[test]
    fn a_reused_cache_draws_the_same_as_a_fresh_one() {
        let rects = [R, PxRect { x: 30, y: 20, w: 61, h: 41 }, R, PxRect { x: 5, y: 5, w: 150, h: 90 }, PxRect { x: 30, y: 20, w: 61, h: 41 }];
        let mut kept = stripes(160, 100);
        for (n, r) in rects.into_iter().enumerate() {
            let blur = [6u8, 28][n % 2];
            let mut fresh = kept.clone();
            fresh.set_clip(fresh_clip(n));
            kept.set_clip(fresh_clip(n));
            draw_glass(&mut fresh, r, 14, &fill(40), &glass(blur, 30, 50, 60), 200);
            draw_glass(&mut kept, r, 14, &fill(40), &glass(blur, 30, 50, 60), 200);
            assert!(fresh.pixels == kept.pixels, "draw {n}");
        }
    }

    fn fresh_clip(n: usize) -> Option<PxRect> {
        Some(PxRect { x: 8, y: 8, w: 140, h: 80 }).filter(|_| n == 3)
    }
}
