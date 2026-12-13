//! Frosted glass: what is already on the canvas under a rounded rect is blurred, then a fill, a
//! tint, a shine along the top and a thin border go over it. Integer maths only in the per-pixel
//! loops (floats are done in software on UEFI), and the blur is done at half resolution.

use crate::anim::ONE;
use crate::canvas::{opacity_to_alpha, Canvas, PxRect, RoundMask};
use crate::theme::{Box_, Glass, Rgb, MAX_BLUR};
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

/// How much of each pixel of a rounded rect is covered (0-255), worked out with integers: a table
/// for one corner, the rest is full or empty.
struct Shape {
    w: i32,
    h: i32,
    rad: i32,
    /// Coverage of the top left corner square, `rad` x `rad`.
    quad: Vec<u8>,
}

impl Shape {
    fn new(w: i32, h: i32, radius: u16) -> Shape {
        let rad = (radius as i32).min(w / 2).min(h / 2).clamp(0, MAX_RADIUS);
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
fn box_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, rad: usize) {
    let d = 2 * rad as u32 + 1;
    let recip = 65536u32.div_ceil(d);
    let mut sums = vec![0u32; w];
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
fn blur_plane(plane: &mut [u8], tmp: &mut [u8], w: usize, h: usize, rad: usize) {
    for _ in 0..3 {
        box_h(plane, tmp, w, h, rad);
        box_v(tmp, plane, w, h, rad);
    }
}

/// Replaces the pixels of `x0..x1` x `y0..y1` under the shape by their blur, `a` 0-255 of the way
/// (and edge pixels by their coverage).
#[allow(clippy::too_many_arguments)]
fn blur_under(out: &mut Canvas, (x0, x1, y0, y1): (i32, i32, i32, i32), origin: (i32, i32), shape: &Shape, blur: u8, a: u8) {
    let (rw, rh) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let (hw, hh) = (rw.div_ceil(2), rh.div_ceil(2));
    let stride = out.width as usize;
    // Half resolution planes: each pixel the average of up to 2 x 2 of the screen's.
    let mut planes = [vec![0u8; hw * hh], vec![0u8; hw * hh], vec![0u8; hw * hh]];
    for hy in 0..hh {
        let (ya, yb) = (y0 as usize + hy * 2, (y0 as usize + hy * 2 + 1).min(y1 as usize - 1));
        for hx in 0..hw {
            let (xa, xb) = (x0 as usize + hx * 2, (x0 as usize + hx * 2 + 1).min(x1 as usize - 1));
            let p = [out.pixels[ya * stride + xa], out.pixels[ya * stride + xb], out.pixels[yb * stride + xa], out.pixels[yb * stride + xb]];
            for (c, plane) in planes.iter_mut().enumerate() {
                let sh = 16 - 8 * c as u32;
                plane[hy * hw + hx] = (p.iter().map(|v| (v >> sh) & 255).sum::<u32>() / 4) as u8;
            }
        }
    }
    let rad = (blur.min(MAX_BLUR) as usize).div_ceil(2).max(1);
    let mut tmp = vec![0u8; hw * hh];
    for plane in planes.iter_mut() {
        blur_plane(plane, &mut tmp, hw, hh, rad);
    }
    // Where each screen column falls between two half resolution ones (weights in quarters).
    let cols: Vec<(usize, usize, u32)> = (0..rw as i32)
        .map(|x| {
            let s = 2 * x - 1;
            let (i, f) = (s.div_euclid(4), s.rem_euclid(4));
            ((i.max(0) as usize).min(hw - 1), ((i + 1).max(0) as usize).min(hw - 1), f as u32)
        })
        .collect();
    for y in y0..y1 {
        let s = 2 * (y - y0) - 1;
        let (i, fy) = (s.div_euclid(4), s.rem_euclid(4) as u32);
        let (ra, rb) = (((i.max(0) as usize).min(hh - 1)) * hw, (((i + 1).max(0) as usize).min(hh - 1)) * hw);
        let ly = y - origin.1;
        let row = y as usize * stride;
        for (k, &(ia, ib, fx)) in cols.iter().enumerate() {
            let x = x0 + k as i32;
            let cov = shape.cov(x - origin.0, ly) as u32;
            if cov == 0 {
                continue;
            }
            let alpha = if a == 255 { cov } else { (cov * a as u32 + 127) / 255 };
            let weights = [(4 - fx) * (4 - fy), fx * (4 - fy), (4 - fx) * fy, fx * fy];
            let mut blurred = 0u32;
            for plane in planes.iter() {
                let v = (plane[ra + ia] as u32 * weights[0] + plane[ra + ib] as u32 * weights[1] + plane[rb + ia] as u32 * weights[2] + plane[rb + ib] as u32 * weights[3] + 8) / 16;
                blurred = blurred << 8 | v;
            }
            let px = &mut out.pixels[row + x as usize];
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
    let Some((x0, x1, y0, y1)) = out.clip(r) else { return };
    let blur = g.blur.min(MAX_BLUR);
    let shine = g.shine.min(100) as u32;
    let border = fade(opacity_to_alpha(g.border_opacity), a);
    let origin = (r.x, r.y);
    let shape = (blur > 0 || shine > 0 || border > 0).then(|| Shape::new(r.w, r.h, radius));
    if let (Some(shape), true) = (&shape, blur > 0) {
        blur_under(out, (x0, x1, y0, y1), origin, shape, blur, a);
    }
    let mask = RoundMask::new(out, r, radius);
    out.fill_mask(&mask, fill.color, fade(opacity_to_alpha(fill.opacity), a));
    out.fill_mask(&mask, g.tint, fade(opacity_to_alpha(g.tint_opacity), a));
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
            for x in x0..x1 {
                let alpha = (shape.cov(x - origin.0, ly) as u32 * line + 127) / 255;
                if alpha > 0 {
                    let px = &mut out.pixels[y as usize * stride + x as usize];
                    *px = blend(*px, Rgb(255, 255, 255), alpha);
                }
            }
        }
    }
    // Border: one pixel just inside the edge.
    if border > 0 {
        let inner = Shape::new(r.w - 2, r.h - 2, radius.saturating_sub(1));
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
    let shape = Shape::new(r.w, r.h, radius);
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
}
