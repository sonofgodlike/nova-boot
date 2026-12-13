//! Animated background images (APNG).

use crate::assets::placement;
use crate::canvas::Canvas;
use crate::par::{run_parts, Parallel, Serial};
use crate::theme::{Fit, Rgb};
use alloc::vec::Vec;

/// The frames of an animated image, each `width * height` XRGB pixels already composited over the
/// background colour, and how long each shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub width: u32,
    pub height: u32,
    pub frames: Vec<Vec<u32>>,
    pub delays_ms: Vec<u32>,
}

impl Clip {
    /// The frame showing at `time_ms`, the frames looping by their delays. `None` without frames.
    pub fn frame_at(&self, time_ms: u32) -> Option<&[u32]> {
        let first = self.frames.first()?;
        // Frames without a delay are never shown.
        let total: u64 = self.frames.iter().zip(&self.delays_ms).map(|(_, &d)| d as u64).sum();
        if total == 0 {
            return Some(first);
        }
        let mut t = time_ms as u64 % total;
        for (frame, &delay) in self.frames.iter().zip(&self.delays_ms) {
            if t < delay as u64 {
                return Some(frame);
            }
            t -= delay as u64;
        }
        Some(first)
    }
}

fn pack(c: Rgb) -> u32 {
    (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32
}

/// Draws the frame showing at `time_ms` (looping) over the whole of `out`, placed as `fit` says,
/// with `fallback` around it.
///
/// Nearest-neighbour scaling with a column map worked out once per call; a row that samples the
/// same source row as the one above is copied from it, and an unscaled row is copied straight
/// from the frame.
pub fn draw_clip(out: &mut Canvas, clip: &Clip, time_ms: u32, fit: Fit, fallback: Rgb) {
    draw_clip_par(out, clip, time_ms, fit, fallback, &Serial);
}

/// [`draw_clip`] in row bands, one per worker of `par`; the same pixels.
pub fn draw_clip_par(out: &mut Canvas, clip: &Clip, time_ms: u32, fit: Fit, fallback: Rgb, par: &dyn Parallel) {
    let (cw, ch) = (out.width as usize, out.height as usize);
    if cw == 0 || ch == 0 || out.pixels.len() < cw * ch {
        return;
    }
    let fb = pack(fallback);
    let (iw, ih) = (clip.width as usize, clip.height as usize);
    let frame = match clip.frame_at(time_ms) {
        Some(f) if iw > 0 && ih > 0 && f.len() >= iw * ih => f,
        _ => {
            out.pixels.fill(fb);
            return;
        }
    };
    let (ax, ay, dw, dh) = placement(clip.width, clip.height, out.width, out.height, fit);
    let (x0, x1) = (ax.max(0), (ax + dw).min(cw as i64));
    let (y0, y1) = (ay.max(0), (ay + dh).min(ch as i64));
    if x0 >= x1 || y0 >= y1 {
        out.pixels.fill(fb);
        return;
    }
    let (x0, x1, y0, y1) = (x0 as usize, x1 as usize, y0 as usize, y1 as usize);
    let unscaled_x = dw == iw as i64;
    // Source column of each visible column: the one under its centre.
    let xmap: Vec<u32> = if unscaled_x {
        Vec::new()
    } else {
        (x0..x1).map(|x| (((2 * (x as i64 - ax) + 1) * iw as i64 / (2 * dw)) as usize).min(iw - 1) as u32).collect()
    };
    let bands = par.workers().clamp(1, ch);
    let band_rows = |b: usize| (b * ch / bands, (b + 1) * ch / bands);
    let mut pieces: Vec<&mut [u32]> = Vec::with_capacity(bands);
    let mut rest: &mut [u32] = &mut out.pixels[..cw * ch];
    for b in 0..bands {
        let (r0, r1) = band_rows(b);
        let (piece, tail) = core::mem::take(&mut rest).split_at_mut((r1 - r0) * cw);
        pieces.push(piece);
        rest = tail;
    }
    run_parts(par, pieces, &|b, band| {
        let (r0, r1) = band_rows(b);
        let mut last_sy = None;
        for y in r0..r1 {
            let start = (y - r0) * cw;
            if y < y0 || y >= y1 {
                band[start..start + cw].fill(fb);
                continue;
            }
            let sy = (((2 * (y as i64 - ay) + 1) * ih as i64 / (2 * dh)) as usize).min(ih - 1);
            if last_sy == Some(sy) {
                band.copy_within(start - cw..start, start);
                continue;
            }
            let row = &mut band[start..start + cw];
            row[..x0].fill(fb);
            row[x1..].fill(fb);
            let src = &frame[sy * iw..sy * iw + iw];
            if unscaled_x {
                let sx = (x0 as i64 - ax) as usize;
                row[x0..x1].copy_from_slice(&src[sx..sx + (x1 - x0)]);
            } else {
                for (d, &m) in row[x0..x1].iter_mut().zip(&xmap) {
                    *d = src[m as usize];
                }
            }
            last_sy = Some(sy);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const FB: Rgb = Rgb(1, 2, 3);
    const R: u32 = 0xff0000;
    const B: u32 = 0x0000ff;
    const G: u32 = 0x00ff00;

    /// A 2x2 clip: frame 0 has red on the left and blue on the right, frame 1 is all green.
    fn clip() -> Clip {
        Clip { width: 2, height: 2, frames: vec![vec![R, B, R, B], vec![G; 4]], delays_ms: vec![100, 200] }
    }

    fn draw(clip: &Clip, w: u32, h: u32, t: u32, fit: Fit) -> Canvas {
        let mut c = Canvas::new(w, h, Rgb(99, 99, 99));
        draw_clip(&mut c, clip, t, fit, FB);
        c
    }

    #[test]
    fn frames_follow_their_delays_and_loop() {
        let c = clip();
        let at = |t: u32| draw(&c, 2, 2, t, Fit::Stretch).pixels[0];
        assert_eq!([at(0), at(99), at(100), at(299), at(300), at(399), at(400)], [R, R, G, G, R, R, G]);
        // u32::MAX % 300 = 195: the green frame.
        assert_eq!(at(u32::MAX), G);
    }

    #[test]
    fn same_size_copies_exactly() {
        let c = draw(&clip(), 2, 2, 0, Fit::Fill);
        assert_eq!(c.pixels, [R, B, R, B]);
    }

    #[test]
    fn fits() {
        let fb = pack(FB);
        let c = clip();
        // Stretch to 4x2: each source column twice.
        assert_eq!(draw(&c, 4, 2, 0, Fit::Stretch).pixels, [R, R, B, B, R, R, B, B]);
        // Fit into 6x2: 2x2 in the middle, fallback either side.
        assert_eq!(draw(&c, 6, 2, 0, Fit::Fit).pixels, [fb, fb, R, B, fb, fb, fb, fb, R, B, fb, fb]);
        // Center in 4x4: unscaled, fallback all round.
        let p = draw(&c, 4, 4, 0, Fit::Center).pixels;
        assert_eq!(p, [fb, fb, fb, fb, fb, R, B, fb, fb, R, B, fb, fb, fb, fb, fb]);
        // Fill into 4x2: scaled to 4x4, the middle rows shown, no fallback.
        assert_eq!(draw(&c, 4, 2, 0, Fit::Fill).pixels, [R, R, B, B, R, R, B, B]);
        // Fit into 2x6: scaled to 2x2 between fallback rows.
        let p = draw(&c, 2, 6, 0, Fit::Fit).pixels;
        assert_eq!(p, [fb, fb, fb, fb, R, B, R, B, fb, fb, fb, fb]);
        // Center with a clip larger than the screen crops its middle.
        let big = Clip { width: 4, height: 1, frames: vec![vec![G, R, B, G]], delays_ms: vec![100] };
        assert_eq!(draw(&big, 2, 1, 0, Fit::Center).pixels, [R, B]);
        // Stretching by 3 vertically copies rows.
        let tall = draw(&c, 2, 6, 0, Fit::Stretch).pixels;
        assert_eq!(tall, [R, B, R, B, R, B, R, B, R, B, R, B]);
    }

    #[test]
    fn broken_clips_show_the_fallback() {
        let fb = pack(FB);
        let empty = Clip { width: 2, height: 2, frames: vec![], delays_ms: vec![] };
        assert!(draw(&empty, 3, 3, 5, Fit::Fill).pixels.iter().all(|&p| p == fb));
        let short = Clip { width: 2, height: 2, frames: vec![vec![R]], delays_ms: vec![100] };
        assert!(draw(&short, 3, 3, 5, Fit::Fill).pixels.iter().all(|&p| p == fb));
        let zero = Clip { width: 0, height: 0, frames: vec![vec![]], delays_ms: vec![100] };
        assert!(draw(&zero, 3, 3, 5, Fit::Fill).pixels.iter().all(|&p| p == fb));
        // Zero delays or fewer delays than frames do not panic.
        let no_delays = Clip { delays_ms: vec![0, 0], ..clip() };
        assert_eq!(draw(&no_delays, 2, 2, 1234, Fit::Fill).pixels[0], R);
        let missing = Clip { delays_ms: vec![], ..clip() };
        assert_eq!(draw(&missing, 2, 2, 1234, Fit::Fill).pixels[0], R);
        // An empty canvas is left alone.
        draw(&clip(), 0, 0, 0, Fit::Fill);
        draw(&clip(), 0, 5, 0, Fit::Fit);
    }

    #[test]
    fn row_bands_on_several_workers_draw_the_same_pixels() {
        use crate::par::tests::Counting;
        use core::sync::atomic::Ordering;
        let (iw, ih) = (7u32, 5u32);
        let pixels: Vec<u32> = (0..iw * ih).map(|i| i * 0x010203).collect();
        let c = Clip { width: iw, height: ih, frames: vec![pixels], delays_ms: vec![100] };
        for (w, h) in [(7, 5), (20, 9), (3, 17), (1, 1), (13, 2)] {
            for fit in [Fit::Fill, Fit::Fit, Fit::Stretch, Fit::Center] {
                let one = draw(&c, w, h, 0, fit);
                let counting = Counting::new(4);
                let mut many = Canvas::new(w, h, Rgb(99, 99, 99));
                draw_clip_par(&mut many, &c, 0, fit, FB, &counting);
                assert_eq!(one.pixels, many.pixels, "{w}x{h} {fit:?}");
                assert_eq!(counting.runs.load(Ordering::Relaxed), 1);
                assert_eq!(counting.jobs.load(Ordering::Relaxed), 4.min(h as usize));
            }
        }
    }

    /// `cargo test --release -p nova-render clip_timings -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn clip_timings() {
        for (w, h, fit) in [(1600, 900, Fit::Fill), (800, 450, Fit::Fill), (1920, 1080, Fit::Fill), (480, 270, Fit::Fit)] {
            let clip = Clip { width: w, height: h, frames: vec![vec![0x123456; (w * h) as usize]; 2], delays_ms: vec![50, 50] };
            let mut c = Canvas::new(1600, 900, FB);
            let start = std::time::Instant::now();
            for i in 0..60 {
                draw_clip(&mut c, &clip, i * 33, fit, FB);
            }
            println!("clip {w}x{h} {fit:?} on 1600x900: {:.2} ms per frame", start.elapsed().as_secs_f64() * 1000.0 / 60.0);
        }
    }
}
