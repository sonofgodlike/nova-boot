//! Looping video backgrounds. The app turns a video into an "NVID" file: a header and JPEGs for
//! each frame. Only the frame being shown is decoded, so memory stays at the file size plus one
//! frame.
//!
//! Layout, little endian. Version 1: "NVID", width, height, delay_ms, count (u32 each), then
//! `count` times a u32 length and that many bytes of JPEG; a length of 0 repeats the frame before.
//! Version 2: "NVI2", width, height, delay_ms, count, strips (1-8), then for each frame `strips`
//! times a u32 length and a JPEG of that horizontal strip; a length of 0 repeats the same strip of
//! the frame before. Strip `i` holds rows `i * height / strips .. (i + 1) * height / strips`.
//! The strips of a frame are decoded at once on several cores (see [`Parallel`]).

use crate::clip::Clip;
use crate::par::{run_parts, Parallel, Serial};
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::sync::atomic::{AtomicBool, Ordering};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;

pub const MAGIC: &[u8; 4] = b"NVID";
pub const MAGIC_V2: &[u8; 4] = b"NVI2";
pub const MAX_VIDEO_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_VIDEO_W: u32 = 3840;
pub const MAX_VIDEO_H: u32 = 2160;
/// 30 seconds.
pub const MAX_VIDEO_MS: u64 = 30_000;
pub const MAX_VIDEO_FRAMES: usize = 1800;
pub const MAX_STRIPS: usize = 8;

/// Whether `bytes` start like a video background (either version).
pub fn is_video(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC) || bytes.starts_with(MAGIC_V2)
}

/// Where a JPEG is in the file: start and length.
type Part = (usize, usize);

pub struct Video {
    pub width: u32,
    pub height: u32,
    delay_ms: u32,
    strips: usize,
    data: Vec<u8>,
    /// Where each frame's strips are in `data`: `strips` entries per frame.
    parts: Vec<Part>,
    /// The frame last fully shown, held as a one-frame clip so it draws like one.
    shown: RefCell<(usize, Clip)>,
    /// The decoded, undimmed RGB of every strip.
    rgb: RefCell<Vec<u8>>,
    /// Which JPEG each strip of `rgb` holds; `None` until decoded, or after a damaged one.
    in_rgb: RefCell<[Option<Part>; MAX_STRIPS]>,
    /// The dimming (0-100) the shown frame was made with.
    dim: Cell<u8>,
    /// The most decoding one strip allocates (the largest of all strips), or `None` when some
    /// strip must be decoded on the calling core only (see [`Video::ap_safe`]).
    strip_memory: Option<usize>,
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// What each channel value becomes under `dim` percent of black, as `Canvas::fill_rect` blends it.
fn dim_table(dim: u8) -> [u8; 256] {
    let keep = 255 - crate::canvas::opacity_to_alpha(dim) as u32;
    core::array::from_fn(|v| ((v as u32 * keep + 127) / 255) as u8)
}

/// The rows of strip `i` of `strips` in a picture `height` rows high.
fn strip_rows(height: usize, strips: usize, i: usize) -> (usize, usize) {
    (i * height / strips, (i + 1) * height / strips)
}

/// Decodes the JPEG `bytes` into `out` (RGB), if it is exactly `w`x`h`.
fn decode_jpeg(bytes: &[u8], w: usize, h: usize, out: &mut [u8]) -> bool {
    let options = DecoderOptions::default()
        .set_max_width(MAX_VIDEO_W as usize)
        .set_max_height(MAX_VIDEO_H as usize)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    if d.decode_headers().is_err() || d.dimensions() != Some((w, h)) || out.len() != w * h * 3 {
        return false;
    }
    d.decode_into(out).is_ok()
}

/// What decoding a JPEG takes, read from its headers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JpegCost {
    /// Baseline or extended sequential with Huffman coding: what the decoder handles in rows.
    /// Progressive, arithmetic-coded and lossless JPEGs are not.
    pub sequential: bool,
    /// About the most the decoder (zune-jpeg 0.5) allocates in all, with room to spare, not
    /// counting the output. Nothing is freed in between on the bootloader's other cores, so it is
    /// the sum of every allocation, not the peak. A sequential JPEG decodes a row of blocks at a
    /// time; one with its components in separate scans, or a progressive one, holds every
    /// coefficient of the picture (2 bytes per sample).
    pub bytes: usize,
}

/// Reads the headers of the JPEG `bytes` up to its first scan. `None` when they cannot be read.
pub fn jpeg_cost(bytes: &[u8]) -> Option<JpegCost> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut at = 2;
    /// Sequential or not, width, height, each component's sampling factors, components.
    type Sof = (bool, usize, usize, [(usize, usize); 4], usize);
    let mut frame: Option<Sof> = None;
    // Bytes of the segments before the scan: some are copied (ICC profiles, Exif).
    let mut headers = 0usize;
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        while *bytes.get(at)? == 0xff {
            at += 1;
        }
        let marker = bytes[at];
        at += 1;
        if matches!(marker, 0x01 | 0xd0..=0xd8) {
            continue;
        }
        let len = u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]) as usize;
        let body = bytes.get(at + 2..at.checked_add(len)?)?;
        headers += len;
        match marker {
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                let h = u16::from_be_bytes([*body.get(1)?, *body.get(2)?]) as usize;
                let w = u16::from_be_bytes([*body.get(3)?, *body.get(4)?]) as usize;
                let n = *body.get(5)? as usize;
                if w == 0 || h == 0 || n == 0 || n > 4 {
                    return None;
                }
                let mut sampling = [(0, 0); 4];
                for (c, s) in sampling.iter_mut().enumerate().take(n) {
                    let f = *body.get(6 + 3 * c + 1)?;
                    *s = ((f >> 4) as usize, (f & 15) as usize);
                    if !(1..=4).contains(&s.0) || !(1..=4).contains(&s.1) {
                        return None;
                    }
                }
                frame = Some((matches!(marker, 0xc0 | 0xc1), w, h, sampling, n));
            }
            0xda => {
                let (sequential, w, h, sampling, n) = frame?;
                let sampling = &sampling[..n];
                let in_first_scan = *body.first()? as usize;
                let hmax = sampling.iter().map(|s| s.0).max()?;
                let vmax = sampling.iter().map(|s| s.1).max()?;
                let (mcus_x, mcus_y) = (w.div_ceil(8 * hmax), h.div_ceil(8 * vmax));
                // One row of blocks, every component at full size, 2 bytes a sample; the
                // decoder keeps it, its upsampled copy and scratch.
                let row = sampling.len() * mcus_x * 8 * hmax * 8 * vmax * 2;
                let mut bytes = 4 * row + 2 * headers + 256 * 1024;
                if !sequential || in_first_scan < sampling.len() {
                    bytes += sampling.iter().map(|&(hs, vs)| mcus_x * mcus_y * hs * vs * 64 * 2).sum::<usize>();
                }
                return Some(JpegCost { sequential, bytes });
            }
            0xd9 => return None,
            _ => {}
        }
        at += len;
    }
}

/// What a strip job may allocate at most: `None` when it must not run where memory is limited
/// at all (see [`JpegCost::sequential`]).
fn strip_memory(bytes: &[u8]) -> Option<usize> {
    jpeg_cost(bytes).filter(|c| c.sequential).map(|c| c.bytes)
}

impl Video {
    /// Checks the file and decodes its first frame.
    pub fn parse(data: Vec<u8>) -> Result<Video, String> {
        let bad = |why: &str| Err(String::from(why));
        if data.len() > MAX_VIDEO_BYTES {
            return bad("the video is too large");
        }
        let (strips, mut at) = if data.starts_with(MAGIC) {
            (1, 20usize)
        } else if data.starts_with(MAGIC_V2) {
            let Some(strips) = u32_at(&data, 20) else { return bad("the video is cut short") };
            (strips as usize, 24)
        } else {
            return bad("not a video background");
        };
        let header = (u32_at(&data, 4), u32_at(&data, 8), u32_at(&data, 12), u32_at(&data, 16));
        let (Some(width), Some(height), Some(delay_ms), Some(count)) = header else { return bad("the video is cut short") };
        if width == 0 || height == 0 || width > MAX_VIDEO_W || height > MAX_VIDEO_H {
            return bad("the video's size is not supported");
        }
        if strips == 0 || strips > MAX_STRIPS || strips > height as usize {
            return bad("the video's strip count is not supported");
        }
        let count = count as usize;
        // A little slack for frame counts rounded up.
        if count == 0 || count > MAX_VIDEO_FRAMES || delay_ms == 0 || delay_ms > 1_000 || count as u64 * delay_ms as u64 > MAX_VIDEO_MS + 1_000 {
            return bad("the video must be at most 30 seconds");
        }
        let mut parts: Vec<Part> = Vec::new();
        if parts.try_reserve_exact(count * strips).is_err() {
            return bad("not enough memory for the video");
        }
        let mut most = Some(0usize);
        for i in 0..count * strips {
            let Some(len) = u32_at(&data, at) else { return bad("the video is cut short") };
            let start = at + 4;
            let end = match start.checked_add(len as usize) {
                Some(end) if end <= data.len() => end,
                _ => return bad("the video is cut short"),
            };
            if len == 0 {
                // The same strip of the frame before; the first frame must have every strip.
                let Some(&previous) = i.checked_sub(strips).and_then(|p| parts.get(p)) else { return bad("the video's first frame is damaged") };
                parts.push(previous);
            } else {
                parts.push((start, len as usize));
                most = most.zip(strip_memory(&data[start..end])).map(|(a, b)| a.max(b));
            }
            at = end;
        }
        let pixels = width as usize * height as usize;
        let mut first = Vec::new();
        let mut rgb = Vec::new();
        if first.try_reserve_exact(pixels).is_err() || rgb.try_reserve_exact(pixels * 3).is_err() {
            return bad("not enough memory for the video");
        }
        first.resize(pixels, 0u32);
        rgb.resize(pixels * 3, 0u8);
        let clip = Clip { width, height, frames: alloc::vec![first], delays_ms: alloc::vec![delay_ms] };
        let video = Video {
            width,
            height,
            delay_ms,
            strips,
            data,
            parts,
            shown: RefCell::new((usize::MAX, clip)),
            rgb: RefCell::new(rgb),
            in_rgb: RefCell::new([None; MAX_STRIPS]),
            dim: Cell::new(0),
            strip_memory: most,
        };
        if !video.show(0, false, &Serial) {
            return bad("the video's first frame is damaged");
        }
        Ok(video)
    }

    /// Whether every strip can be decoded where a job may allocate at most `limit` bytes (see
    /// [`Parallel::job_memory_limit`]): each is a sequential JPEG needing no more than that.
    /// When not, [`Video::with_frame`] decodes the strips on the calling core, one by one.
    pub fn ap_safe(&self, limit: usize) -> bool {
        self.strip_memory.is_some_and(|m| m <= limit)
    }

    /// The strips of frame `index`.
    fn frame_parts(&self, index: usize) -> &[Part] {
        self.parts.get(index * self.strips..(index + 1) * self.strips).unwrap_or(&[])
    }

    /// Makes frame `index` the shown one: decodes the strips that differ from what is decoded
    /// already, then converts (dims) the rows that changed, or all of them when `redim`. A damaged
    /// strip leaves its rows as they were; returns whether every strip is now frame `index`'s.
    fn show(&self, index: usize, redim: bool, par: &dyn Parallel) -> bool {
        let want = self.frame_parts(index);
        if want.len() != self.strips {
            return false;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let mut in_rgb = self.in_rgb.borrow_mut();
        let todo: Vec<usize> = (0..self.strips).filter(|&s| in_rgb[s] != Some(want[s])).collect();
        // Strips whose rows the shown frame needs anew.
        let mut convert = [false; MAX_STRIPS];
        let mut rgb = self.rgb.borrow_mut();
        if !todo.is_empty() {
            let ok: Vec<AtomicBool> = todo.iter().map(|_| AtomicBool::new(false)).collect();
            // The RGB of the strips to decode, in `todo` order.
            let mut pieces: Vec<&mut [u8]> = Vec::with_capacity(todo.len());
            let mut rest: &mut [u8] = &mut rgb[..];
            let mut taken = 0;
            for &s in &todo {
                let (y0, y1) = strip_rows(h, self.strips, s);
                let (_, tail) = core::mem::take(&mut rest).split_at_mut(y0 * w * 3 - taken);
                let (piece, tail) = tail.split_at_mut((y1 - y0) * w * 3);
                pieces.push(piece);
                rest = tail;
                taken = y1 * w * 3;
            }
            let (data, strips) = (&self.data, self.strips);
            // Strips that may need more memory than a job is allowed are decoded here.
            let decode: &dyn Parallel = match par.job_memory_limit() {
                Some(limit) if !self.ap_safe(limit) => &Serial,
                _ => par,
            };
            run_parts(decode, pieces, &|j, out| {
                let s = todo[j];
                let (start, len) = want[s];
                let (y0, y1) = strip_rows(h, strips, s);
                let done = data.get(start..start + len).is_some_and(|bytes| decode_jpeg(bytes, w, y1 - y0, out));
                ok[j].store(done, Ordering::Relaxed);
            });
            for (j, &s) in todo.iter().enumerate() {
                if ok[j].load(Ordering::Relaxed) {
                    in_rgb[s] = Some(want[s]);
                    convert[s] = true;
                } else {
                    // Its RGB may be half written: decoded again when next needed.
                    in_rgb[s] = None;
                }
            }
        }
        if redim {
            for s in 0..self.strips {
                convert[s] |= in_rgb[s].is_some();
            }
        }
        let all = (0..self.strips).all(|s| in_rgb[s] == Some(want[s]));
        let mut shown = self.shown.borrow_mut();
        if all {
            shown.0 = index;
        }
        if convert.iter().any(|&c| c) {
            // Dimmed here, on the video's own pixels, which are far fewer than the screen's;
            // in row bands, one per worker.
            let table = dim_table(self.dim.get());
            let strips = self.strips;
            let bands = par.workers().clamp(1, h);
            let mut pieces: Vec<&mut [u32]> = Vec::with_capacity(bands);
            let mut rest: &mut [u32] = &mut shown.1.frames[0][..];
            for b in 0..bands {
                let (y0, y1) = strip_rows(h, bands, b);
                let (piece, tail) = core::mem::take(&mut rest).split_at_mut((y1 - y0) * w);
                pieces.push(piece);
                rest = tail;
            }
            let rgb: &[u8] = &rgb;
            run_parts(par, pieces, &|b, out| {
                let (y0, y1) = strip_rows(h, bands, b);
                for y in y0..y1 {
                    let s = (0..strips).find(|&s| strip_rows(h, strips, s).1 > y).unwrap_or(0);
                    if !convert[s] {
                        continue;
                    }
                    let row = &mut out[(y - y0) * w..(y - y0 + 1) * w];
                    for (p, c) in row.iter_mut().zip(rgb[y * w * 3..(y + 1) * w * 3].chunks_exact(3)) {
                        *p = (table[c[0] as usize] as u32) << 16 | (table[c[1] as usize] as u32) << 8 | table[c[2] as usize] as u32;
                    }
                }
            });
        }
        all
    }

    /// The frame showing at `time_ms`, looping, dimmed by `dim` percent, as a one-frame clip.
    /// Decoding and dimming are spread over `par`.
    pub fn with_frame<R>(&self, time_ms: u32, dim: u8, par: &dyn Parallel, f: impl FnOnce(&Clip) -> R) -> R {
        let count = self.parts.len() / self.strips;
        let total = count as u64 * self.delay_ms as u64;
        let index = ((time_ms as u64 % total) / self.delay_ms as u64) as usize;
        let redim = self.dim.replace(dim) != dim;
        if redim || self.shown.borrow().0 != index {
            // Decodes only the strips that differ: a repeated frame decodes nothing.
            self.show(index, redim, par);
        }
        f(&self.shown.borrow().1)
    }

    /// The frame on show as RGBA, for the still image.
    pub fn rgba(&self) -> Vec<u8> {
        self.shown.borrow().1.frames[0].iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]).collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::par::tests::Counting;
    use crate::par::Serial;
    use crate::testjpeg::{encode, encode_as, Kind};
    use core::sync::atomic::Ordering;

    /// A picture of 8x8 tiles, each its own colour (as Y, Cb, Cr).
    fn tile(x: u32, y: u32) -> [u8; 3] {
        let (tx, ty) = (x / 8, y / 8);
        [(40 + tx * 23 + ty * 7) as u8, (100 + tx * 11) as u8, (90 + ty * 13) as u8]
    }

    /// Rows `y0..y0 + h` of the tile picture `w` wide, as one JPEG.
    fn band(w: u32, y0: u32, h: u32, shift: u32) -> Vec<u8> {
        encode(w, h, false, &|x, y| {
            let [a, b, c] = tile(x, y + y0);
            [a.wrapping_add(shift as u8), b, c]
        })
    }

    fn solid(w: u32, h: u32, ycc: [u8; 3]) -> Vec<u8> {
        encode(w, h, false, &|_, _| ycc)
    }

    fn header(magic: &[u8; 4], fields: &[u32]) -> Vec<u8> {
        let mut out = magic.to_vec();
        for f in fields {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out
    }

    fn nvid1(w: u32, h: u32, delay: u32, frames: &[Vec<u8>]) -> Vec<u8> {
        let mut out = header(b"NVID", &[w, h, delay, frames.len() as u32]);
        for f in frames {
            out.extend_from_slice(&(f.len() as u32).to_le_bytes());
            out.extend_from_slice(f);
        }
        out
    }

    pub(crate) fn nvid2(w: u32, h: u32, delay: u32, strips: u32, frames: &[Vec<Vec<u8>>]) -> Vec<u8> {
        let mut out = header(b"NVI2", &[w, h, delay, frames.len() as u32, strips]);
        for f in frames {
            for s in f {
                out.extend_from_slice(&(s.len() as u32).to_le_bytes());
                out.extend_from_slice(s);
            }
        }
        out
    }

    /// The tile picture `w`x`h` cut into `strips` strips as the app cuts it (`shift` brightens it).
    pub(crate) fn strips_of(w: u32, h: u32, strips: u32, shift: u32) -> Vec<Vec<u8>> {
        (0..strips).map(|i| {
            let (y0, y1) = (i * h / strips, (i + 1) * h / strips);
            band(w, y0, y1 - y0, shift)
        }).collect()
    }

    fn frame(v: &Video, t: u32, dim: u8, par: &dyn Parallel) -> Vec<u32> {
        v.with_frame(t, dim, par, |c| c.frames[0].clone())
    }

    fn close(a: &[u32], b: &[u32], tolerance: i32) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(&p, &q)| (0..3).all(|c| ((p >> (8 * c) & 255) as i32 - (q >> (8 * c) & 255) as i32).abs() <= tolerance))
    }

    #[test]
    fn version_one_still_loads() {
        let data = nvid1(32, 16, 100, &[band(32, 0, 16, 0), Vec::new(), band(32, 0, 16, 40)]);
        assert!(is_video(&data));
        let v = Video::parse(data).unwrap();
        assert_eq!((v.width, v.height), (32, 16));
        let a = frame(&v, 0, 0, &Serial);
        assert_eq!(frame(&v, 150, 0, &Serial), a, "an empty frame repeats the one before");
        assert_ne!(frame(&v, 250, 0, &Serial), a);
        assert_eq!(v.rgba().len(), 32 * 16 * 4);
    }

    #[test]
    fn strips_give_the_same_picture_as_one_jpeg() {
        let (w, h) = (64, 64);
        let whole = Video::parse(nvid1(w, h, 100, &[band(w, 0, h, 0)])).unwrap();
        let striped = Video::parse(nvid2(w, h, 100, 4, &[strips_of(w, h, 4, 0)])).unwrap();
        let counting = Counting::new(3);
        assert!(close(&frame(&whole, 0, 30, &Serial), &frame(&striped, 0, 30, &counting), 2));
        assert!(counting.runs.load(Ordering::Relaxed) > 0, "the frame is converted through Parallel");
    }

    #[test]
    fn strips_are_decoded_through_parallel_and_empty_ones_kept() {
        let (w, h) = (32, 32);
        let a = strips_of(w, h, 4, 0);
        let b = strips_of(w, h, 4, 60);
        // Frame 1 changes strip 1 only; frame 2 repeats frame 1 whole.
        let frames = [a.clone(), vec![Vec::new(), b[1].clone(), Vec::new(), Vec::new()], vec![Vec::new(); 4]];
        let v = Video::parse(nvid2(w, h, 100, 4, &frames)).unwrap();
        let counting = Counting::new(1);
        let first = frame(&v, 0, 0, &counting);
        let jobs = counting.jobs.load(Ordering::Relaxed);
        let second = frame(&v, 100, 0, &counting);
        // One strip decoded, then one band converted (one worker).
        assert_eq!(counting.jobs.load(Ordering::Relaxed) - jobs, 2);
        let rows = |p: &[u32], r: core::ops::Range<usize>| p[r.start * w as usize..r.end * w as usize].to_vec();
        assert_eq!(rows(&first, 0..8), rows(&second, 0..8));
        assert_ne!(rows(&first, 8..16), rows(&second, 8..16));
        assert_eq!(rows(&first, 16..32), rows(&second, 16..32));
        let expected = Video::parse(nvid2(w, h, 100, 4, &[vec![a[0].clone(), b[1].clone(), a[2].clone(), a[3].clone()]])).unwrap();
        assert_eq!(second, frame(&expected, 0, 0, &Serial));
        // A repeated frame decodes nothing.
        let runs = counting.runs.load(Ordering::Relaxed);
        assert_eq!(frame(&v, 200, 0, &counting), second);
        assert_eq!(counting.runs.load(Ordering::Relaxed), runs);
        // A new dim converts again without decoding.
        let jobs = counting.jobs.load(Ordering::Relaxed);
        let dimmed = frame(&v, 200, 50, &counting);
        assert_eq!(counting.jobs.load(Ordering::Relaxed) - jobs, 1);
        let table = dim_table(50);
        let by_hand: Vec<u32> = second.iter().map(|&p| (0..3).map(|c| (table[(p >> (8 * c) & 255) as usize] as u32) << (8 * c)).sum()).collect();
        assert_eq!(dimmed, by_hand);
    }

    #[test]
    fn strip_rows_are_split_evenly() {
        // 30 rows in 4 strips: 0..7, 7..15, 15..22, 22..30.
        let colours = [[30, 128, 128], [90, 128, 128], [160, 128, 128], [230, 128, 128]];
        let bounds = [0u32, 7, 15, 22, 30];
        let strips: Vec<Vec<u8>> = (0..4).map(|i| solid(16, bounds[i + 1] - bounds[i], colours[i])).collect();
        let v = Video::parse(nvid2(16, 30, 100, 4, &[strips])).unwrap();
        let px = frame(&v, 0, 0, &Serial);
        for i in 0..4 {
            for y in bounds[i]..bounds[i + 1] {
                let p = px[(y * 16) as usize];
                assert!(((p & 255) as i32 - colours[i][0] as i32).abs() <= 2, "row {y}: {p:06x}");
            }
        }
    }

    #[test]
    fn four_k_is_accepted() {
        let (w, h) = (MAX_VIDEO_W, MAX_VIDEO_H);
        assert_eq!((w, h), (3840, 2160));
        let strips = (0..4).map(|_| solid(w, h / 4, [120, 128, 128])).collect();
        let v = Video::parse(nvid2(w, h, 100, 4, &[strips])).unwrap();
        assert_eq!(frame(&v, 0, 0, &Counting::new(4)).len(), (w * h) as usize);
        assert!(Video::parse(nvid1(w + 8, 8, 100, &[solid(w + 8, 8, [1, 2, 3])])).is_err());
    }

    #[test]
    fn bad_videos_are_errors_not_panics() {
        let (w, h) = (16, 16);
        let good = strips_of(w, h, 2, 0);
        // Strip counts out of range, or more strips than rows.
        assert!(Video::parse(nvid2(w, h, 100, 0, &[vec![]])).is_err());
        assert!(Video::parse(nvid2(w, h, 100, 9, &[vec![band(w, 0, 1, 0); 9]])).is_err());
        assert!(Video::parse(nvid2(8, 2, 100, 4, &[vec![solid(8, 1, [1, 2, 3]); 4]])).is_err());
        // A first frame with an empty strip.
        assert!(Video::parse(nvid2(w, h, 100, 2, &[vec![good[0].clone(), Vec::new()]])).is_err());
        assert!(Video::parse(nvid1(w, h, 100, &[Vec::new()])).is_err());
        // Strips the wrong height for the header (the halves swapped for 4 and 12 rows).
        assert!(Video::parse(nvid2(w, h, 100, 2, &[vec![band(w, 0, 4, 0), band(w, 4, 12, 0)]])).is_err());
        // Fewer frames than the count says.
        let mut short = nvid2(w, h, 100, 2, &[good.clone(), good.clone()]);
        short[16..20].copy_from_slice(&3u32.to_le_bytes());
        assert!(Video::parse(short).is_err());
        // Every cut of a good file, and junk lengths.
        let full = nvid2(w, h, 100, 2, &[good.clone(), vec![Vec::new(), good[1].clone()]]);
        assert!(Video::parse(full.clone()).is_ok());
        for cut in 0..full.len() {
            assert!(Video::parse(full[..cut].to_vec()).is_err(), "cut at {cut}");
        }
        let mut junk = full.clone();
        junk[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Video::parse(junk).is_err());
        let v1 = nvid1(w, h, 100, &[band(w, 0, h, 0)]);
        for cut in 0..v1.len() {
            assert!(Video::parse(v1[..cut].to_vec()).is_err(), "v1 cut at {cut}");
        }
    }

    /// The tile picture cut into strips, each JPEG laid out as `kind` says.
    fn strips_as(w: u32, h: u32, strips: u32, shift: u32, kind: Kind) -> Vec<Vec<u8>> {
        (0..strips).map(|i| {
            let (y0, y1) = (i * h / strips, (i + 1) * h / strips);
            encode_as(w, y1 - y0, false, kind, &|x, y| {
                let [a, b, c] = tile(x, y + y0);
                [a.wrapping_add(shift as u8), b, c]
            })
        }).collect()
    }

    #[test]
    fn jpeg_headers_tell_what_decoding_takes() {
        let (w, h) = (256, 64);
        let pick = |x: u32, y: u32| tile(x, y);
        let baseline = jpeg_cost(&encode(w, h, false, &pick)).unwrap();
        let separate = jpeg_cost(&encode_as(w, h, false, Kind::Separate, &pick)).unwrap();
        let progressive = jpeg_cost(&encode_as(w, h, false, Kind::Progressive, &pick)).unwrap();
        assert!(baseline.sequential && separate.sequential && !progressive.sequential);
        // Separate scans and progressive JPEGs hold every coefficient: 2 bytes a sample.
        let whole = (w * h * 3 * 2) as usize;
        // (Give or take the scan headers.)
        assert!(separate.bytes >= baseline.bytes + whole - 64);
        assert!(progressive.bytes >= baseline.bytes + whole - 64);
        // A taller picture costs more only when it is held whole.
        let tall = |kind| jpeg_cost(&encode_as(w, 4 * h, false, kind, &pick)).unwrap().bytes;
        assert_eq!(tall(Kind::Baseline), baseline.bytes);
        assert!(tall(Kind::Progressive) > progressive.bytes + 3 * whole - 1);
        // Arithmetic coding (SOF9), lossless (SOF3), and headers that cannot be read.
        for marker in [0xc3u8, 0xc9, 0xca] {
            let mut jpeg = encode(w, h, false, &pick);
            let sof = jpeg.windows(2).position(|m| m == [0xff, 0xc0]).unwrap();
            jpeg[sof + 1] = marker;
            assert!(!jpeg_cost(&jpeg).unwrap().sequential, "{marker:x}");
        }
        assert_eq!(jpeg_cost(&[]), None);
        assert_eq!(jpeg_cost(&[0xff, 0xd8, 0xff, 0xd9]), None);
        let jpeg = encode(w, h, false, &pick);
        for cut in 0..jpeg.iter().position(|&b| b == 0xda).unwrap() {
            assert_eq!(jpeg_cost(&jpeg[..cut]), None, "cut at {cut}");
        }
    }

    #[test]
    fn progressive_strips_play_but_are_decoded_on_the_calling_core() {
        let (w, h) = (64, 32);
        let frames = [strips_as(w, h, 4, 0, Kind::Progressive), strips_as(w, h, 4, 60, Kind::Progressive)];
        let v = Video::parse(nvid2(w, h, 100, 4, &frames)).unwrap();
        assert!(!v.ap_safe(usize::MAX));
        let baseline = Video::parse(nvid2(w, h, 100, 4, &[strips_of(w, h, 4, 0), strips_of(w, h, 4, 60)])).unwrap();
        assert!(baseline.ap_safe(16 << 20) && !baseline.ap_safe(1000));
        // The cores of the bootloader: 16 MB a job.
        let cores = Counting::limited(3, 16 << 20);
        let second = frame(&v, 100, 0, &cores);
        // No strip went to the other cores: only the 3 bands of dimming did.
        assert_eq!(cores.jobs.load(Ordering::Relaxed), 3);
        assert_eq!(second, frame(&baseline, 100, 0, &Serial), "the same picture as baseline strips");
        assert_ne!(second, frame(&v, 0, 0, &Serial));
        // Baseline strips do go to the cores, unless a job may not have their memory.
        let cores = Counting::limited(3, 16 << 20);
        frame(&baseline, 0, 0, &cores);
        assert_eq!(cores.jobs.load(Ordering::Relaxed), 4 + 3);
        let tiny = Counting::limited(3, 1000);
        frame(&baseline, 100, 0, &tiny);
        assert_eq!(tiny.jobs.load(Ordering::Relaxed), 3);
        // Without a limit (the app, tests), progressive strips go through `par` as before.
        let free = Counting::new(3);
        frame(&v, 100, 0, &free);
        assert_eq!(free.jobs.load(Ordering::Relaxed), 4 + 3);
    }

    #[test]
    fn a_damaged_strip_keeps_the_last_picture() {
        let (w, h) = (16, 16);
        let good = strips_of(w, h, 2, 0);
        let mut broken = strips_of(w, h, 2, 50);
        broken[0].truncate(10);
        let v = Video::parse(nvid2(w, h, 100, 2, &[good, broken])).unwrap();
        let first = frame(&v, 0, 0, &Serial);
        let second = frame(&v, 100, 0, &Serial);
        let half = (w * h / 2) as usize;
        assert_eq!(first[..half], second[..half], "the damaged strip keeps its rows");
        assert_ne!(first[half..], second[half..], "the good strip shows");
    }
}
