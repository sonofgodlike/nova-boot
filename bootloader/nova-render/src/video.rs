//! Looping video backgrounds. The app turns a video into an "NVID" file: a header and one JPEG per
//! frame. Only the frame being shown is decoded, so memory stays at the file size plus one frame.
//!
//! Layout, little endian: "NVID", width, height, delay_ms, count (u32 each), then `count` times
//! a u32 length and that many bytes of JPEG. A length of 0 repeats the frame before it.

use crate::clip::Clip;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;

pub const MAGIC: &[u8; 4] = b"NVID";
pub const MAX_VIDEO_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_VIDEO_W: u32 = 1280;
pub const MAX_VIDEO_H: u32 = 720;
/// 30 seconds.
pub const MAX_VIDEO_MS: u64 = 30_000;
pub const MAX_VIDEO_FRAMES: usize = 1800;

pub struct Video {
    pub width: u32,
    pub height: u32,
    delay_ms: u32,
    data: Vec<u8>,
    /// Where each frame's JPEG is in `data`.
    frames: Vec<(usize, usize)>,
    /// The frame last decoded, held as a one-frame clip so it draws like one.
    shown: RefCell<(usize, Clip)>,
    rgb: RefCell<Vec<u8>>,
    /// The dimming (0-100) the shown frame was made with.
    dim: Cell<u8>,
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// What each channel value becomes under `dim` percent of black, as `Canvas::fill_rect` blends it.
fn dim_table(dim: u8) -> [u8; 256] {
    let keep = 255 - crate::canvas::opacity_to_alpha(dim) as u32;
    core::array::from_fn(|v| ((v as u32 * keep + 127) / 255) as u8)
}

impl Video {
    /// Checks the file and decodes its first frame.
    pub fn parse(data: Vec<u8>) -> Result<Video, String> {
        let bad = |why: &str| Err(String::from(why));
        if data.len() > MAX_VIDEO_BYTES {
            return bad("the video is too large");
        }
        if !data.starts_with(MAGIC) {
            return bad("not a video background");
        }
        let header = (u32_at(&data, 4), u32_at(&data, 8), u32_at(&data, 12), u32_at(&data, 16));
        let (Some(width), Some(height), Some(delay_ms), Some(count)) = header else { return bad("the video is cut short") };
        if width == 0 || height == 0 || width > MAX_VIDEO_W || height > MAX_VIDEO_H {
            return bad("the video's size is not supported");
        }
        let count = count as usize;
        // A little slack for frame counts rounded up.
        if count == 0 || count > MAX_VIDEO_FRAMES || delay_ms == 0 || delay_ms > 1_000 || count as u64 * delay_ms as u64 > MAX_VIDEO_MS + 1_000 {
            return bad("the video must be at most 30 seconds");
        }
        let mut frames = Vec::with_capacity(count);
        let mut at = 20usize;
        for _ in 0..count {
            let Some(len) = u32_at(&data, at) else { return bad("the video is cut short") };
            let start = at + 4;
            let end = match start.checked_add(len as usize) {
                Some(end) if end <= data.len() => end,
                _ => return bad("the video is cut short"),
            };
            match frames.last().copied() {
                Some(previous) if len == 0 => frames.push(previous),
                _ => frames.push((start, len as usize)),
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
        let video = Video { width, height, delay_ms, data, frames, shown: RefCell::new((usize::MAX, clip)), rgb: RefCell::new(rgb), dim: Cell::new(0) };
        if !video.decode(0) {
            return bad("the video's first frame is damaged");
        }
        Ok(video)
    }

    /// Decodes frame `index` into the shown frame; a damaged one leaves the last frame up.
    fn decode(&self, index: usize) -> bool {
        let Some(&(start, len)) = self.frames.get(index) else { return false };
        let options = DecoderOptions::default()
            .set_max_width(MAX_VIDEO_W as usize)
            .set_max_height(MAX_VIDEO_H as usize)
            .jpeg_set_out_colorspace(ColorSpace::RGB);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(&self.data[start..start + len]), options);
        if d.decode_headers().is_err() || d.dimensions() != Some((self.width as usize, self.height as usize)) {
            return false;
        }
        let mut rgb = self.rgb.borrow_mut();
        if d.decode_into(&mut rgb).is_err() {
            return false;
        }
        let mut shown = self.shown.borrow_mut();
        shown.0 = index;
        // Dimmed here, on the video's own pixels, which are far fewer than the screen's.
        let dim = dim_table(self.dim.get());
        for (out, p) in shown.1.frames[0].iter_mut().zip(rgb.chunks_exact(3)) {
            *out = (dim[p[0] as usize] as u32) << 16 | (dim[p[1] as usize] as u32) << 8 | dim[p[2] as usize] as u32;
        }
        true
    }

    /// The frame showing at `time_ms`, looping, dimmed by `dim` percent, as a one-frame clip.
    pub fn with_frame<R>(&self, time_ms: u32, dim: u8, f: impl FnOnce(&Clip) -> R) -> R {
        let total = self.frames.len() as u64 * self.delay_ms as u64;
        let index = ((time_ms as u64 % total) / self.delay_ms as u64) as usize;
        let redim = self.dim.replace(dim) != dim;
        let last = self.shown.borrow().0;
        if redim {
            self.decode(index);
        } else if last != index {
            // A repeated frame is already on show.
            if self.frames.get(last) == self.frames.get(index) {
                self.shown.borrow_mut().0 = index;
            } else {
                self.decode(index);
            }
        }
        f(&self.shown.borrow().1)
    }

    /// The frame on show as RGBA, for the still image.
    pub fn rgba(&self) -> Vec<u8> {
        self.shown.borrow().1.frames[0].iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]).collect()
    }
}
