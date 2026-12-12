//! Procedural live backgrounds. A frame is a pure function of the time, so the preview at time t
//! is the boot screen at time t.
//!
//! Nothing is carried from one frame to the next: every star, flake and column takes its place from
//! a hash of (seed, index) and the time. Integer maths only (the UEFI target does floats in
//! software), and the work is proportional to what is drawn, except the gradient, which works out
//! one line and copies it into every row.

use crate::assets::Assets;
use crate::canvas::{Canvas, PxRect};
use crate::motion::{Effect, EffectKind, MAX_EFFECT_COLORS, MAX_SPEED, MIN_SPEED};
use crate::text;
use crate::theme::Rgb;
use alloc::vec::Vec;

/// Draws `effect` over `out` (the still background) as it looks at `time_ms`. `font` is the
/// family used by effects that draw characters.
pub fn draw_effect(out: &mut Canvas, effect: &Effect, time_ms: u32, assets: &Assets, font: &str) {
    if out.width == 0 || out.height == 0 || out.pixels.len() < out.width as usize * out.height as usize {
        return;
    }
    // At most u32::MAX * 4: no product below overflows a u64.
    let t = time_ms as u64 * effect.speed.clamp(MIN_SPEED, MAX_SPEED) as u64 / 100;
    let density = effect.density.clamp(1, 100) as u32;
    let seed = effect.seed;
    match effect.kind {
        EffectKind::Gradient => gradient(out, t, &palette(effect, &GRADIENT_COLOURS), density, seed),
        EffectKind::Starfield => starfield(out, t, &palette(effect, &STAR_COLOURS), density, seed),
        EffectKind::Matrix => matrix(out, t, &palette(effect, &MATRIX_COLOURS), density, seed, assets, font),
        EffectKind::Snow => snow(out, t, &palette(effect, &SNOW_COLOURS), density, seed),
    }
}

const GRADIENT_COLOURS: [Rgb; 3] = [Rgb(18, 28, 78), Rgb(86, 36, 118), Rgb(16, 92, 118)];
const STAR_COLOURS: [Rgb; 3] = [Rgb(255, 255, 255), Rgb(184, 204, 255), Rgb(255, 238, 200)];
const MATRIX_COLOURS: [Rgb; 1] = [Rgb(40, 255, 90)];
const SNOW_COLOURS: [Rgb; 2] = [Rgb(255, 255, 255), Rgb(220, 236, 255)];

/// The effect's colours (at most [`MAX_EFFECT_COLORS`]), or `defaults` when it has none.
fn palette(effect: &Effect, defaults: &[Rgb]) -> Vec<Rgb> {
    let own = &effect.colors[..effect.colors.len().min(MAX_EFFECT_COLORS)];
    if own.is_empty() { defaults.to_vec() } else { own.to_vec() }
}

/// A well-mixed 32-bit hash of three numbers.
fn hash(a: u32, b: u32, c: u32) -> u32 {
    fn mix(mut x: u32) -> u32 {
        x = x.wrapping_add(0x9E37_79B9);
        x ^= x >> 16;
        x = x.wrapping_mul(0x7FEB_352D);
        x ^= x >> 15;
        x = x.wrapping_mul(0x846C_A68B);
        x ^ (x >> 16)
    }
    mix(mix(mix(a) ^ b) ^ c)
}

/// Sine of `turn` 65536ths of a full turn, times 16384 (Bhaskara's approximation, within 0.2 %).
fn sin_q14(turn: u32) -> i64 {
    const HALF: i64 = 0x8000;
    let a = (turn & 0xFFFF) as i64;
    let (u, sign) = if a < HALF { (a, 1) } else { (a - HALF, -1) };
    let s = u * (HALF - u);
    sign * (16 * s * 16384) / (5 * HALF * HALF - 4 * s)
}

fn cos_q14(turn: u32) -> i64 {
    sin_q14(turn.wrapping_add(0x4000))
}

fn pack(c: Rgb) -> u32 {
    (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32
}

/// `a` mixed towards `b` by `f` out of 65536.
fn mix16(a: Rgb, b: Rgb, f: u32) -> Rgb {
    let m = |a: u8, b: u8| ((a as u32 * (65536 - f) + b as u32 * f + 32768) >> 16) as u8;
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// `fg` over `bg` with `alpha` out of 255.
fn over(fg: Rgb, bg: Rgb, alpha: u32) -> Rgb {
    mix16(bg, fg, alpha.min(255) * 65536 / 255)
}

/// A diagonal blend through the colours (and back to the first), drifting along the diagonal: one
/// full cycle in 24 s at speed 100. Density sets how much of the cycle fits on the screen; the seed
/// sets where it starts and which way the diagonal leans.
fn gradient(out: &mut Canvas, t: u64, colours: &[Rgb], density: u32, seed: u32) {
    let (w, h) = (out.width as usize, out.height as usize);
    if colours.len() == 1 {
        out.pixels.fill(pack(colours[0]));
        return;
    }
    const PERIOD_MS: u64 = 24_000;
    let n = colours.len() as u64;
    let full = n << 16;
    // Row y is row 0 moved along by y / 2 pixels.
    let span = (w + h / 2) as u64;
    let line_len = w + h / 2 + 1;
    let halves = (density as u64).div_ceil(25); // 1..=4 half cycles across the diagonal
    let phase = (hash(seed, 0, 0) as u64 % full) + (t % PERIOD_MS) * full / PERIOD_MS;
    let line: Vec<u32> = (0..line_len as u64)
        .map(|u| {
            let pos = (u * full * halves / (2 * span) + phase) % full;
            let (i, f) = ((pos >> 16) as usize, pos & 0xFFFF);
            // Smoothstep, so each colour rests a moment before the next.
            let f = (f * f * (3 * 65536 - 2 * f)) >> 32;
            pack(mix16(colours[i], colours[(i + 1) % colours.len()], f as u32))
        })
        .collect();
    let lean = hash(seed, 0, 1) & 1 == 1;
    for (y, row) in out.pixels.chunks_exact_mut(w).take(h).enumerate() {
        let start = if lean { (h - 1 - y) / 2 } else { y / 2 };
        row.copy_from_slice(&line[start..start + w]);
    }
}

/// Where star `i` is at time `t`: its distance from the centre and position. `None` when the
/// screen is empty.
#[derive(Debug, Clone, Copy)]
struct Star {
    #[cfg_attr(not(test), allow(dead_code))] // read by the tests
    cycle: u32,
    /// Distance from the centre in pixels.
    r: i64,
    /// 65536ths of the way through its flight.
    progress: u64,
    turn: u32,
}

/// Each star flies out from near the centre on a fresh heading every cycle (2.5-5.5 s), faster as
/// it comes closer, like points rushing past in perspective.
fn star(i: u32, seed: u32, t: u64, w: i64, h: i64) -> Option<Star> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let period = 2_500 + (hash(seed, i, 1) % 3_000) as u64;
    let since = t + hash(seed, i, 2) as u64 % period;
    let cycle = (since / period) as u32;
    let progress = (since % period) * 65536 / period;
    let rmax = (w + h) / 2;
    // Distance at the start of the flight; the depth goes from 1 down to 1/16.
    let depth_r = 2 + (hash(seed ^ cycle, i, 3) as i64 % (rmax / 8).max(1));
    Some(Star { cycle, r: star_r(depth_r, progress), progress, turn: hash(seed ^ cycle, i, 4) & 0xFFFF })
}

fn star_r(depth_r: i64, progress: u64) -> i64 {
    depth_r * 65536 / (65536 - (progress as i64 * 15 / 16))
}

fn starfield(out: &mut Canvas, t: u64, colours: &[Rgb], density: u32, seed: u32) {
    let (w, h) = (out.width as i64, out.height as i64);
    let (cx, cy) = (w / 2, h / 2);
    for i in 0..density * 6 {
        let Some(s) = star(i, seed, t, w, h) else { return };
        let (cos, sin) = (cos_q14(s.turn), sin_q14(s.turn));
        let at = |r: i64| (cx + r * cos / 16384, cy + r * sin / 16384);
        let (x, y) = at(s.r);
        if x < -2 || y < -2 || x >= w + 2 || y >= h + 2 {
            continue;
        }
        let colour = colours[hash(seed, i, 5) as usize % colours.len()];
        let alpha = ((s.progress * 3 / 2) >> 8).min(255) as u32;
        // A streak back to where it was 50 ms (theme time) before.
        let period = 2_500 + (hash(seed, i, 1) % 3_000) as u64;
        let back = s.progress.saturating_sub(50 * 65536 / period);
        let depth_r = s.r * (65536 - (s.progress as i64 * 15 / 16)) / 65536;
        let (px, py) = at(star_r(depth_r, back));
        let steps = (x - px).abs().max((y - py).abs()).min(24);
        for k in 0..=steps {
            let (sx, sy) = if steps == 0 { (x, y) } else { (px + (x - px) * k / steps, py + (y - py) * k / steps) };
            put(out, sx, sy, colour, alpha * (k as u32 + 1) / (steps as u32 + 1));
        }
        if s.progress > 42_000 {
            for (dx, dy) in [(1, 0), (0, 1), (1, 1)] {
                put(out, x + dx, y + dy, colour, alpha * 3 / 4);
            }
        }
    }
}

/// Blends one pixel; off-screen does nothing.
fn put(out: &mut Canvas, x: i64, y: i64, c: Rgb, alpha: u32) {
    if x >= 0 && y >= 0 && x < out.width as i64 && y < out.height as i64 {
        out.blend(x as i32, y as i32, c, alpha.min(255) as u8);
    }
}

#[derive(Debug, Clone, Copy)]
struct Flake {
    #[cfg_attr(not(test), allow(dead_code))] // read by the tests
    cycle: u32,
    x: i64,
    y: i64,
    /// 0 (small, far, slow) to 2 (large, near, fast).
    size: u32,
}

/// Flake `i` falls 18-66 px a second (larger ones faster), swaying a few pixels side to side, and
/// starts at a new column each time it reaches the bottom.
fn flake(i: u32, seed: u32, t: u64, w: i64, h: i64) -> Flake {
    const MARGIN: i64 = 4;
    let size = [0, 0, 0, 1, 1, 2][hash(seed, i, 1) as usize % 6];
    let speed = 18 + size as u64 * 18 + (hash(seed, i, 2) % 12) as u64;
    let range = (h + 2 * MARGIN) as u64;
    let fallen = t * speed / 1000 + hash(seed, i, 3) as u64 % range;
    let cycle = (fallen / range) as u32;
    let y = (fallen % range) as i64 - MARGIN;
    let x0 = (hash(seed ^ cycle, i, 4) as u64 % w.max(1) as u64) as i64;
    let sway_period = 2_500 + (hash(seed, i, 5) % 3_000) as u64;
    let turn = ((t % sway_period) * 65536 / sway_period) as u32 + hash(seed, i, 6);
    let amplitude = 4 + size as i64 * 5;
    let x = (x0 + amplitude * sin_q14(turn) / 16384).rem_euclid(w.max(1));
    Flake { cycle, x, y, size }
}

fn snow(out: &mut Canvas, t: u64, colours: &[Rgb], density: u32, seed: u32) {
    let (w, h) = (out.width as i64, out.height as i64);
    for i in 0..density * 4 {
        let f = flake(i, seed, t, w, h);
        let colour = colours[hash(seed, i, 7) as usize % colours.len()];
        let alpha = 150 + f.size * 45;
        match f.size {
            0 => put(out, f.x, f.y, colour, alpha),
            1 => {
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    put(out, f.x + dx, f.y + dy, colour, alpha * 3 / 4);
                }
            }
            _ => {
                for dy in -1..=1i64 {
                    for dx in -1..=1i64 {
                        let a = match dx.abs() + dy.abs() {
                            0 => alpha,
                            1 => alpha * 2 / 3,
                            _ => alpha / 4,
                        };
                        put(out, f.x + dx, f.y + dy, colour, a);
                    }
                }
            }
        }
    }
}

const MATRIX_CHARS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ$+-*/=%<>#&@";

/// Columns of characters falling 6-18 rows a second, each with a trail of 8-23 characters fading
/// into the background. Density is the share of columns in use. Without the font each character
/// is a small block.
fn matrix(out: &mut Canvas, t: u64, colours: &[Rgb], density: u32, seed: u32, assets: &Assets, font: &str) {
    let (w, h) = (out.width as i64, out.height as i64);
    let size = (out.height / 45).clamp(10, 40) as u16;
    let has_font = assets.has_font(font);
    let (cw, ch) = if has_font {
        let (mw, mh) = text::measure(assets, font, size, "M");
        (mw.max(4) as i64, mh.max(6) as i64)
    } else {
        (size as i64 * 5 / 8, size as i64)
    };
    let (slots, rows) = ((w + cw - 1) / cw, (h + ch - 1) / ch); // signed: no div_ceil
    // Each character laid out the first time it is drawn in this frame, not every time.
    let mut laid: Vec<Option<text::Laid>> = (0..MATRIX_CHARS.len()).map(|_| None).collect();
    for col in 0..slots.min(u32::MAX as i64) as u32 {
        if hash(seed, col, 1) % 100 >= density {
            continue;
        }
        let speed = 6 + (hash(seed, col, 2) % 13) as u64;
        let trail = 8 + (hash(seed, col, 3) % 16) as i64;
        let cycle_len = (rows + trail + (hash(seed, col, 4) as i64 % (rows + 1))) as u64;
        let fallen = t * speed / 1000 + hash(seed, col, 5) as u64 % cycle_len;
        let (cycle, head) = ((fallen / cycle_len) as u32, (fallen % cycle_len) as i64);
        let colour = colours[hash(seed, col, 6) as usize % colours.len()];
        let lead = over(Rgb(255, 255, 255), colour, 150);
        let flicker_ms = 250 + (hash(seed, col, 7) % 500) as u64;
        let x = col as i64 * cw;
        for k in 0..trail {
            let row = head - k;
            if row < 0 {
                break;
            }
            if row >= rows {
                continue;
            }
            let y = row * ch;
            let bg = out.get((x + cw / 2).min(w - 1) as u32, (y + ch / 2).min(h - 1) as u32);
            let c = if k == 0 { lead } else { over(colour, bg, (255 * (trail - k) / trail) as u32) };
            // A quarter of the characters keep changing; the rest stay for the whole fall.
            let cell = hash(seed ^ cycle, col, row as u32);
            let tick = if cell.is_multiple_of(4) { (t / flicker_ms) as u32 } else { 0 };
            let which = hash(cell, tick, 8) as usize % MATRIX_CHARS.len();
            if has_font {
                let slot = &mut laid[which];
                if slot.is_none() {
                    let mut buf = [0u8; 4];
                    *slot = text::lay_out(assets, font, size, (MATRIX_CHARS[which] as char).encode_utf8(&mut buf));
                }
                if let Some(l) = slot {
                    text::draw_laid(out, assets, l, x as i32, y as i32, c, 255);
                }
            } else {
                let (bw, bh) = (cw * 3 / 5, ch * 3 / 5);
                out.fill_rect(PxRect { x: (x + (cw - bw) / 2) as i32, y: (y + (ch - bh) / 2) as i32, w: bw as i32, h: bh as i32 }, c, 100);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::EffectKind;
    use crate::theme::{parse_theme, Rgb, Theme};
    use std::path::Path;

    const BG: Rgb = Rgb(10, 20, 30);
    const KINDS: [EffectKind; 4] = [EffectKind::Gradient, EffectKind::Starfield, EffectKind::Matrix, EffectKind::Snow];

    fn theme() -> Theme {
        parse_theme(
            r##"{
            "version": 1,
            "background": { "image": null, "fit": "fill", "color": "#000000", "dim": 0 },
            "fonts": [ { "file": "DejaVuSans.ttf", "family": "Main" } ],
            "menu": {
                "rect": { "x": {"pct": 0.0, "px": 0}, "y": {"pct": 0.0, "px": 0},
                          "w": {"pct": 100.0, "px": 0}, "h": {"pct": 100.0, "px": 0} },
                "layout": "list", "item_height": 40, "spacing": 4, "font": "Main", "size": 20,
                "color": "#ffffff", "selected_color": "#000000",
                "highlight": { "color": "#ffcc00", "opacity": 100, "radius": 0, "padding": 0 },
                "panel": null, "icon_size": 32, "show_icons": true
            },
            "title": null, "countdown": null, "icons": {}
        }"##,
        )
        .unwrap()
    }

    fn assets() -> Assets {
        let read = |name: &str| std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)).ok();
        let (a, problems) = Assets::load(&theme(), &read);
        assert_eq!(problems, []);
        a
    }

    fn effect(kind: EffectKind) -> Effect {
        Effect { kind, speed: 100, density: 50, colors: Vec::new(), seed: 7 }
    }

    fn render(e: &Effect, w: u32, h: u32, t: u32, a: &Assets) -> Canvas {
        let mut c = Canvas::new(w, h, BG);
        draw_effect(&mut c, e, t, a, "Main");
        c
    }

    fn changed(c: &Canvas) -> usize {
        let bg = Canvas::new(1, 1, BG).pixels[0];
        c.pixels.iter().filter(|&&p| p != bg).count()
    }

    fn rgb(p: u32) -> Rgb {
        Rgb((p >> 16) as u8, (p >> 8) as u8, p as u8)
    }

    #[test]
    fn same_inputs_same_pixels_and_time_moves_them() {
        let a = assets();
        for kind in KINDS {
            let e = effect(kind);
            let one = render(&e, 160, 90, 5_000, &a);
            assert_eq!(one.pixels, render(&e, 160, 90, 5_000, &a).pixels, "{kind:?} is not pure");
            assert_ne!(one.pixels, render(&e, 160, 90, 6_000, &a).pixels, "{kind:?} does not move");
            let other_seed = Effect { seed: 8, ..e.clone() };
            assert_ne!(one.pixels, render(&other_seed, 160, 90, 5_000, &a).pixels, "{kind:?} ignores the seed");
        }
    }

    #[test]
    fn gradient_replaces_everything_and_drifts_slowly() {
        let a = assets();
        let e = Effect { colors: vec![Rgb(255, 0, 0), Rgb(0, 0, 255)], ..effect(EffectKind::Gradient) };
        let c = render(&e, 200, 120, 1_000, &a);
        assert_eq!(changed(&c), c.pixels.len(), "the gradient covers the background");
        assert!(c.pixels.iter().all(|&p| rgb(p).1 == 0), "only blends of red and blue");
        let distinct: std::collections::BTreeSet<u32> = c.pixels.iter().copied().collect();
        assert!(distinct.len() > 20, "a blend, not flat bands: {}", distinct.len());
        // One frame later (33 ms) nothing jumps.
        let next = render(&e, 200, 120, 1_033, &a);
        for (p, q) in c.pixels.iter().zip(&next.pixels) {
            let (p, q) = (rgb(*p), rgb(*q));
            assert!(p.0.abs_diff(q.0) <= 6 && p.2.abs_diff(q.2) <= 6, "{p:?} -> {q:?}");
        }
        // One colour fills.
        let one = Effect { colors: vec![Rgb(1, 2, 3)], ..e };
        assert!(render(&one, 20, 10, 99, &a).pixels.iter().all(|&p| p == 0x010203));
    }

    #[test]
    fn particle_effects_draw_over_the_background() {
        let a = assets();
        for kind in [EffectKind::Starfield, EffectKind::Matrix, EffectKind::Snow] {
            let c = render(&effect(kind), 320, 180, 4_000, &a);
            let n = changed(&c);
            assert!(n > 20 && n < c.pixels.len() / 2, "{kind:?} changed {n} pixels");
        }
    }

    #[test]
    fn density_means_more() {
        let a = assets();
        for kind in [EffectKind::Starfield, EffectKind::Matrix, EffectKind::Snow] {
            let sum = |density: u8| -> usize {
                let e = Effect { density, ..effect(kind) };
                (0..4).map(|i| changed(&render(&e, 320, 180, 3_000 + i * 700, &a))).sum()
            };
            let (few, many) = (sum(5), sum(100));
            assert!(many > few * 3, "{kind:?}: density 5 -> {few}, 100 -> {many}");
        }
    }

    #[test]
    fn speed_scales_time() {
        let a = assets();
        for kind in KINDS {
            let fast = Effect { speed: 200, ..effect(kind) };
            assert_eq!(render(&fast, 120, 80, 2_000, &a).pixels, render(&effect(kind), 120, 80, 4_000, &a).pixels, "{kind:?}");
            // Out-of-range speeds are clamped to 25..=400.
            let wild = Effect { speed: 9_999, ..effect(kind) };
            let max = Effect { speed: 400, ..effect(kind) };
            assert_eq!(render(&wild, 60, 40, 1_234, &a).pixels, render(&max, 60, 40, 1_234, &a).pixels, "{kind:?}");
        }
    }

    #[test]
    fn colours_are_used() {
        let a = assets();
        let red = vec![Rgb(255, 0, 0)];
        let black = Rgb(0, 0, 0);
        for kind in [EffectKind::Starfield, EffectKind::Snow] {
            let e = Effect { colors: red.clone(), density: 100, ..effect(kind) };
            let mut c = Canvas::new(200, 100, black);
            draw_effect(&mut c, &e, 2_500, &a, "Main");
            assert!(c.pixels.iter().any(|&p| p != 0), "{kind:?} drew nothing");
            assert!(c.pixels.iter().all(|&p| p & 0xffff == 0), "{kind:?} drew a colour other than red");
        }
        let e = Effect { colors: red, density: 100, ..effect(EffectKind::Matrix) };
        let mut c = Canvas::new(200, 100, black);
        draw_effect(&mut c, &e, 2_500, &a, "Main");
        let reddish = c.pixels.iter().filter(|&&p| p != 0).all(|&p| rgb(p).0 >= rgb(p).1 && rgb(p).0 >= rgb(p).2);
        assert!(reddish && c.pixels.iter().any(|&p| p != 0));
    }

    #[test]
    fn matrix_without_its_font_draws_blocks() {
        let a = assets();
        let mut c = Canvas::new(200, 120, BG);
        draw_effect(&mut c, &effect(EffectKind::Matrix), 3_000, &a, "No such font");
        assert!(changed(&c) > 50);
        let with_font = render(&effect(EffectKind::Matrix), 200, 120, 3_000, &a);
        assert_ne!(c.pixels, with_font.pixels);
    }

    #[test]
    fn extreme_inputs_do_not_panic() {
        let a = assets();
        for kind in KINDS {
            for (speed, density, seed) in [(400, 100, u32::MAX), (25, 1, 0), (0, 0, 1), (u16::MAX, u8::MAX, 5)] {
                let e = Effect { kind, speed, density, colors: vec![Rgb(9, 9, 9); 7], seed };
                for t in [0, 1, u32::MAX / 2, u32::MAX - 1, u32::MAX] {
                    for (w, h) in [(0, 0), (1, 1), (3, 200), (200, 3), (64, 48)] {
                        render(&e, w, h, t, &a);
                    }
                }
            }
        }
    }

    #[test]
    fn stars_fly_outwards_and_flakes_fall() {
        // One star seen over 100 ms steps of one cycle moves away from the centre.
        let (w, h) = (400i64, 300i64);
        let mut last = None;
        for step in 0..10 {
            let s = star(3, 7, 600 + step * 100, w, h);
            if let (Some((r0, c0)), Some(s)) = (last, s) {
                if s.cycle == c0 {
                    assert!(s.r >= r0, "step {step}: {} < {r0}", s.r);
                }
            }
            last = s.map(|s| (s.r, s.cycle));
        }
        // A flake moves down within its cycle.
        let mut last = None;
        for step in 0..20 {
            let f = flake(5, 7, step * 50, 400, 300);
            if let Some((y0, c0)) = last {
                if f.cycle == c0 {
                    assert!(f.y >= y0, "step {step}");
                }
            }
            last = Some((f.y, f.cycle));
        }
    }

    /// Times each effect on a 1600x900 frame: `cargo test --release -p nova-render effect_timings -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn effect_timings() {
        let a = assets();
        for kind in KINDS {
            let e = Effect { density: 100, ..effect(kind) };
            let mut c = Canvas::new(1600, 900, BG);
            let start = std::time::Instant::now();
            let frames = 60;
            for i in 0..frames {
                draw_effect(&mut c, &e, 10_000 + i * 33, &a, "Main");
            }
            println!("{kind:?}: {:.2} ms per frame (density 100)", start.elapsed().as_secs_f64() * 1000.0 / frames as f64);
        }
    }
}
