//! Theme assets: fonts by family and decoded images by file name, plus image scaling and drawing.

use crate::canvas::{Canvas, PxRect};
use crate::clip::Clip;
use crate::video::Video;
use crate::text::MAX_GLYPH_EM;
use crate::theme::{Fit, Problem, Rgb, Theme, MAX_FONT_BYTES, MAX_IMAGE_BYTES, MAX_IMAGE_H, MAX_IMAGE_W, MAX_TEXT};
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_png::{BlendOp, DisposeOp};

/// A decoded image: `rgba` holds `width * height` pixels, 4 bytes each, straight (not premultiplied) alpha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Fonts and images a theme refers to, loaded once.
pub struct Assets {
    fonts: BTreeMap<String, fontdue::Font>,
    images: BTreeMap<String, Image>,
    /// The background image's frames when it is animated.
    clips: BTreeMap<String, Clip>,
    /// The background when it is a video.
    videos: BTreeMap<String, Video>,
    /// Glyphs already rasterised, so each frame does not rasterise them again.
    glyphs: RefCell<GlyphCache>,
    /// Spreads drawing the moving background over the CPU's cores; [`Serial`](crate::par::Serial)
    /// unless [`set_parallel`](Self::set_parallel) says otherwise.
    parallel: &'static dyn crate::par::Parallel,
}

/// Rasterised glyphs by font family, then by (size, glyph index): the bitmap's width and its
/// coverage bytes, exactly as fontdue returned them.
#[derive(Default)]
struct GlyphCache {
    fonts: BTreeMap<String, BTreeMap<(u16, u16), (usize, Vec<u8>)>>,
    bytes: usize,
}

/// The most coverage bytes kept; when a new glyph would go past it the cache starts again. The
/// largest glyph drawn (4 ems at size 200) is about 640 KB.
const MAX_GLYPH_CACHE_BYTES: usize = 8 * 1024 * 1024;

/// Why a file was not read, for [`Assets::load_checked`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// Not there, or could not be read.
    Missing,
    /// Not read because it is this many bytes, more than [`MAX_IMAGE_BYTES`] or [`MAX_FONT_BYTES`]
    /// allows (the bootloader checks the size before reading, so a huge file cannot use up memory).
    TooBig(u64),
}

/// The images buttons and labels show, with their paths in the theme (`buttons[0].image`), only
/// as many as the theme may have.
pub fn widget_images(theme: &Theme) -> impl Iterator<Item = (String, &String)> {
    let buttons = theme.buttons.iter().take(crate::theme::MAX_BUTTONS).enumerate().filter_map(|(i, b)| Some((format!("buttons[{i}].image"), b.image.as_ref()?)));
    let labels = theme.labels.iter().take(crate::theme::MAX_LABELS).enumerate().filter_map(|(i, l)| Some((format!("labels[{i}].image"), l.image.as_ref()?)));
    buttons.chain(labels)
}

/// `what is too big: N bytes, at most M MB allowed`.
fn too_big(what: &str, bytes: u64, max: usize) -> String {
    format!("{what} is too big: {bytes} bytes, at most {} MB allowed", max / (1024 * 1024))
}

impl Assets {
    /// Loads the theme's fonts, background image and icons with `read` (file name to bytes, `None` when
    /// missing). Anything that cannot be loaded becomes a [`Problem`] and is left out.
    pub fn load(theme: &Theme, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> (Assets, Vec<Problem>) {
        Assets::load_checked(theme, &|name: &str| read(name).ok_or(Unread::Missing))
    }

    /// [`load`](Self::load) with a reader that can also say a file was too big to read.
    pub fn load_checked(theme: &Theme, read: &dyn Fn(&str) -> Result<Vec<u8>, Unread>) -> (Assets, Vec<Problem>) {
        let mut assets = Assets { fonts: BTreeMap::new(), images: BTreeMap::new(), clips: BTreeMap::new(), videos: BTreeMap::new(), glyphs: RefCell::default(), parallel: &crate::par::Serial };
        let mut problems = Vec::new();
        let mut problem = |path: String, message: String| problems.push(Problem { path, message });

        for (i, f) in theme.fonts.iter().enumerate() {
            let path = format!("fonts[{i}].file");
            let bytes = match read(&f.file) {
                Ok(bytes) => bytes,
                Err(Unread::Missing) => {
                    problem(path, format!("font file \"{}\" not found", f.file));
                    continue;
                }
                Err(Unread::TooBig(n)) => {
                    problem(path, too_big(&format!("font file \"{}\"", f.file), n, MAX_FONT_BYTES));
                    continue;
                }
            };
            if bytes.len() > MAX_FONT_BYTES {
                problem(path, too_big(&format!("font file \"{}\"", f.file), bytes.len() as u64, MAX_FONT_BYTES));
                continue;
            }
            match fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()) {
                Ok(font) => {
                    // Kept anyway: draw_text boxes over-large glyphs instead of rasterising them.
                    if let Some(message) = oversized_glyph(&font) {
                        problem(path, message);
                    }
                    assets.fonts.entry(f.family.clone()).or_insert(font);
                }
                Err(e) => problem(path, format!("cannot load font \"{}\": {e}", f.file)),
            }
        }

        let images = theme.background.image.iter().map(|name| ("background.image".to_string(), name));
        let icons = theme.icons.iter().map(|(class, name)| (format!("icons.{class}"), name));
        let widgets = widget_images(theme);
        // Names that failed already have a problem; an image used twice is loaded (and reported) once.
        let mut failed: Vec<&String> = Vec::new();
        let pointer = theme.pointer.image.iter().map(|name| ("pointer.image".to_string(), name));
        for (path, name) in images.chain(icons).chain(widgets).chain(pointer) {
            if assets.images.contains_key(name.as_str()) || failed.contains(&name) {
                continue;
            }
            let result = match read(name) {
                Err(Unread::Missing) => Err(format!("image file \"{name}\" not found")),
                Err(Unread::TooBig(n)) => Err(format!("cannot load image \"{name}\": {}", too_big("file", n, MAX_IMAGE_BYTES))),
                Ok(bytes) if path == "background.image" && crate::video::is_video(&bytes) => match Video::parse(bytes) {
                    Ok(video) => {
                        let still = Image { width: video.width, height: video.height, rgba: video.rgba() };
                        assets.videos.insert(name.clone(), video);
                        Ok(still)
                    }
                    Err(e) => Err(format!("cannot load video \"{name}\": {e}")),
                },
                Ok(bytes) => {
                    let still = decode_image(&bytes).map_err(|e| format!("cannot load image \"{name}\": {e}"));
                    // Only the background moves; an animated icon shows its first frame.
                    if still.is_ok() && path == "background.image" {
                        if let Some(clip) = decode_clip(&bytes, theme.background.color) {
                            assets.clips.insert(name.clone(), clip);
                        }
                    }
                    still
                }
            };
            match result {
                Ok(img) => {
                    assets.images.insert(name.clone(), img);
                }
                Err(message) => {
                    failed.push(name);
                    problem(path, message);
                }
            }
        }
        (assets, problems)
    }

    /// Drops the decoded background image (unless an icon uses the same file), to free its memory
    /// once a [`Frame`](crate::scene::Frame) has scaled it. Frames made later have no background
    /// image and show the fallback colour. An animated background's [`clip`](Self::clip) is kept:
    /// it is drawn anew every frame.
    pub fn release_background(&mut self, theme: &Theme) {
        if let Some(name) = &theme.background.image {
            if !theme.icons.values().any(|icon| icon == name) && !widget_images(theme).any(|(_, img)| img == name) && theme.pointer.image.as_ref() != Some(name) {
                self.images.remove(name);
            }
        }
    }

    /// Draws the moving background with `parallel` (the bootloader's cores) from now on.
    pub fn set_parallel(&mut self, parallel: &'static dyn crate::par::Parallel) {
        self.parallel = parallel;
    }

    pub fn has_font(&self, family: &str) -> bool {
        self.fonts.contains_key(family)
    }

    /// The still image; for an animated PNG, its default image (the first frame).
    pub fn image(&self, name: &str) -> Option<&Image> {
        self.images.get(name)
    }

    /// The frames of `name` when it is the background image and animated (an APNG with at least
    /// two frames that fit in [`MAX_CLIP_BYTES`]).
    pub fn clip(&self, name: &str) -> Option<&Clip> {
        self.clips.get(name)
    }

    /// The video `name`, when it is the background and a video.
    pub fn video(&self, name: &str) -> Option<&Video> {
        self.videos.get(name)
    }

    /// Whether `name` is a background that moves: an animated image or a video.
    pub fn moves(&self, name: &str) -> bool {
        self.clips.contains_key(name) || self.videos.contains_key(name)
    }

    /// Draws the moving background `name` as it looks at `time_ms`, dimmed by `dim` percent.
    pub fn draw_moving(&self, out: &mut crate::canvas::Canvas, name: &str, time_ms: u32, fit: Fit, fallback: Rgb, dim: u8) {
        if let Some(clip) = self.clips.get(name) {
            crate::clip::draw_clip_par(out, clip, time_ms, fit, fallback, self.parallel);
            let all = crate::canvas::PxRect { x: 0, y: 0, w: out.width as i32, h: out.height as i32 };
            out.fill_rect(all, Rgb(0, 0, 0), dim);
        } else if let Some(video) = self.videos.get(name) {
            // The frame comes dimmed; the colour around it is dimmed to match.
            let keep = 255 - crate::canvas::opacity_to_alpha(dim) as u32;
            let dimmed = |v: u8| ((v as u32 * keep + 127) / 255) as u8;
            let around = Rgb(dimmed(fallback.0), dimmed(fallback.1), dimmed(fallback.2));
            video.with_frame(time_ms, dim, self.parallel, |frame| crate::clip::draw_clip_par(out, frame, 0, fit, around, self.parallel));
        }
    }

    pub(crate) fn font(&self, family: &str) -> Option<&fontdue::Font> {
        self.fonts.get(family)
    }

    /// Calls `draw` with the width and coverage of glyph `glyph` of `family` at `size`, which
    /// `raster` makes the first time it is asked for.
    pub(crate) fn with_glyph<R>(
        &self,
        family: &str,
        size: u16,
        glyph: u16,
        raster: impl FnOnce() -> (usize, Vec<u8>),
        draw: impl FnOnce(usize, &[u8]) -> R,
    ) -> R {
        let key = (size, glyph);
        let mut cache = self.glyphs.borrow_mut();
        if !cache.fonts.get(family).is_some_and(|m| m.contains_key(&key)) {
            let (width, coverage) = raster();
            if cache.bytes + coverage.len() > MAX_GLYPH_CACHE_BYTES {
                *cache = GlyphCache::default();
            }
            cache.bytes += coverage.len();
            cache.fonts.entry(family.to_string()).or_default().insert(key, (width, coverage));
        }
        let (width, coverage) = &cache.fonts[family][&key];
        draw(*width, coverage)
    }
}

/// Describes the first glyph that is larger than [`MAX_GLYPH_EM`] ems at the largest text size.
fn oversized_glyph(font: &fontdue::Font) -> Option<String> {
    let limit = MAX_GLYPH_EM * MAX_TEXT as usize + 2;
    (0..font.glyph_count()).find_map(|i| {
        let m = font.metrics_indexed(i, MAX_TEXT as f32);
        (m.width > limit || m.height > limit).then(|| {
            format!("glyph {i} is {}x{} px at size {MAX_TEXT}, the font looks damaged", m.width, m.height)
        })
    })
}

/// Decodes a PNG or JPEG (told apart by their magic bytes) to RGBA. Images over
/// [`MAX_IMAGE_BYTES`](crate::theme::MAX_IMAGE_BYTES) or `MAX_IMAGE_W` x `MAX_IMAGE_H` are refused.
pub fn decode_image(bytes: &[u8]) -> Result<Image, String> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(too_big("file", bytes.len() as u64, MAX_IMAGE_BYTES));
    }
    // The decoders' own size limits are larger than ours; ours is checked after reading the header,
    // before any pixels are decoded.
    let options = DecoderOptions::default()
        .set_strict_mode(true)
        .png_set_strip_to_8bit(true)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut d = zune_png::PngDecoder::new_with_options(ZCursor::new(bytes), options);
        d.decode_headers().map_err(|e| format!("bad PNG: {e:?}"))?;
        let (w, h) = d.dimensions().ok_or("bad PNG: no size")?;
        check_size(w, h)?;
        let space = d.colorspace().ok_or("bad PNG: no colour type")?;
        let pixels = d.decode().map_err(|e| format!("bad PNG: {e:?}"))?;
        let pixels = pixels.u8().ok_or("bad PNG: not 8 bits per channel")?;
        to_rgba(w, h, space, &pixels)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
        d.decode_headers().map_err(|e| format!("bad JPEG: {e:?}"))?;
        let (w, h) = d.dimensions().ok_or("bad JPEG: no size")?;
        check_size(w, h)?;
        let space = d.output_colorspace().ok_or("bad JPEG: no colour space")?;
        let pixels = d.decode().map_err(|e| format!("bad JPEG: {e:?}"))?;
        to_rgba(w, h, space, &pixels)
    } else {
        Err("not a PNG or JPEG file".to_string())
    }
}

/// The most bytes an animated image's decoded frames may take; past it frames are dropped evenly.
pub const MAX_CLIP_BYTES: usize = 192 * 1024 * 1024;
/// The most frames kept of an animated image; past it frames are dropped evenly.
pub const MAX_CLIP_FRAMES: usize = 1024;

/// The most pixels of animation frames decoded (each frame counts its own region): past it the
/// rest of the animation is left out. Every frame must be decoded, also the dropped ones, and
/// a 20 MB file of large, highly compressed frames could otherwise keep the PC decoding for
/// minutes at every boot. 256 Mi pixels is about 30 frames at 3840x2160 or 128 at 1920x1080.
pub const MAX_CLIP_DECODE_PIXELS: u64 = 256 * 1024 * 1024;
/// Memory left free after the frames, for what the boot screen allocates afterwards and cannot
/// do without (the scaled background, the frame being drawn and the one on screen, a copy
/// buffer: up to 33 MB each at 3840x2160, and glyphs): running out there stops the PC.
pub const CLIP_HEADROOM_BYTES: usize = 160 * 1024 * 1024;
/// Frame-sized buffers in use while decoding (the canvas, a saved region, the decoder's output,
/// 16-bit samples and its inflated data), also left free.
pub const CLIP_WORK_FRAMES: usize = 8;
/// The pieces memory is probed in, at least.
const PROBE_PIECE: usize = 4 * 1024 * 1024;

/// What an animated image may take.
#[derive(Debug, Clone, Copy)]
struct ClipLimits {
    /// Decoded frames kept.
    bytes: usize,
    /// Pixels decoded.
    pixels: u64,
}

/// The frames of an animated PNG composited over `bg`, or `None` when `bytes` is not an APNG with
/// at least two frames, is damaged, or not even two frames fit in [`MAX_CLIP_BYTES`] and the
/// memory free (keeping [`CLIP_HEADROOM_BYTES`] spare): then the still image is shown. Frames past
/// [`MAX_CLIP_DECODE_PIXELS`] are left out. Delays of 0 show 100 ms, shorter than 20 ms show 20 ms.
pub fn decode_clip(bytes: &[u8], bg: Rgb) -> Option<Clip> {
    decode_clip_limited(bytes, bg, ClipLimits { bytes: MAX_CLIP_BYTES, pixels: MAX_CLIP_DECODE_PIXELS }, &mut free_bytes)
}

/// How many of `total` bytes can be allocated at once in pieces of `piece` bytes (all of them,
/// or fewer when the memory runs out). Everything is given back before returning; nothing is
/// written, so it is quick.
fn free_bytes(total: usize, piece: usize) -> usize {
    let piece = piece.max(1);
    let mut held: Vec<Vec<u8>> = Vec::new();
    if held.try_reserve_exact(total.div_ceil(piece)).is_err() {
        return 0;
    }
    let mut got = 0;
    while got < total {
        let n = piece.min(total - got);
        let mut v: Vec<u8> = Vec::new();
        if v.try_reserve_exact(n).is_err() {
            break;
        }
        held.push(v);
        got += n;
    }
    got
}

/// One APNG frame region, checked to lie inside the image.
struct Region {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

/// `fcTL` sizes, checked against the image before anything is allocated for it.
fn region(w: usize, h: usize, x: usize, y: usize, iw: usize, ih: usize) -> Option<Region> {
    let fits = w > 0 && h > 0 && x.checked_add(w)? <= iw && y.checked_add(h)? <= ih;
    fits.then_some(Region { x, y, w, h })
}

/// Walks the chunks of an APNG without decoding: its size and the number of animation frames
/// (an `fcTL` followed straight away by `IDAT` or `fdAT`, as the decoder counts them). `None`
/// unless it has an `acTL`, a size within the limits, no interlacing (frames smaller than the
/// image are placed wrongly by the decoder then) and every `fcTL` inside the image.
///
/// Only the frames within `pixels` (each counting its own region) are counted.
fn scan_apng(bytes: &[u8], pixels: u64) -> Option<(usize, usize, usize)> {
    let be32 = |at: usize| -> Option<usize> { Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize) };
    let (mut at, mut size, mut animated, mut frames, mut after_fctl) = (8, None, false, 0usize, false);
    // Pixels of the frames counted so far, the region of the last fcTL, and whether a frame
    // went past `pixels` (no later one is counted then).
    let (mut used, mut area, mut over) = (0u64, 0u64, false);
    while at + 8 <= bytes.len() {
        let len = be32(at)?;
        let kind = bytes.get(at + 4..at + 8)?;
        let data = bytes.get(at + 8..(at + 8).checked_add(len)?)?;
        match kind {
            b"IHDR" if data.len() == 13 => {
                let (w, h) = (be32(at + 8)?, be32(at + 12)?);
                if w == 0 || h == 0 || w > MAX_IMAGE_W as usize || h > MAX_IMAGE_H as usize || data[12] != 0 {
                    return None;
                }
                size = Some((w, h));
            }
            b"acTL" => animated = true,
            b"fcTL" => {
                let (iw, ih) = size?;
                let f = |i: usize| be32(at + 8 + i);
                if len != 26 {
                    return None;
                }
                let r = region(f(4)?, f(8)?, f(12)?, f(16)?, iw, ih)?;
                area = (r.w * r.h) as u64;
            }
            b"IDAT" | b"fdAT" if after_fctl && !over => {
                if used + area > pixels {
                    over = true;
                } else {
                    used += area;
                    frames += 1;
                }
            }
            b"IEND" => break,
            _ => {}
        }
        after_fctl = kind == b"fcTL";
        at += 12 + len;
    }
    let (w, h) = size?;
    animated.then_some((w, h, frames))
}

/// `num / den` seconds in milliseconds (a zero `den` means 100), 0 as 100, and at least 20.
fn delay_ms(num: u16, den: u16) -> u32 {
    let den = if den == 0 { 100 } else { den as u32 };
    match num as u32 * 1000 / den {
        0 => 100,
        ms => ms.max(20),
    }
}

/// A zeroed buffer of `n` elements, or `None` when the memory is not there.
fn zeroed<T: Clone + Default>(n: usize) -> Option<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).ok()?;
    v.resize(n, T::default());
    Some(v)
}

/// [`decode_clip`] within `limits`, keeping as many frames as `free(want, piece)` (bytes that can
/// be allocated of `want`, in pieces of `piece`) says fit, with memory to spare.
fn decode_clip_limited(bytes: &[u8], bg: Rgb, limits: ClipLimits, free: &mut dyn FnMut(usize, usize) -> usize) -> Option<Clip> {
    if bytes.len() > MAX_IMAGE_BYTES || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let (w, h, count) = scan_apng(bytes, limits.pixels)?;
    let frame_bytes = w * h * 4;
    let keep = count.min(limits.bytes / frame_bytes).min(MAX_CLIP_FRAMES);
    if keep < 2 {
        return None;
    }
    // Fewer frames when the memory is not there; the rest of the boot screen must still fit.
    let spare = CLIP_HEADROOM_BYTES + CLIP_WORK_FRAMES * frame_bytes;
    let room = free(spare + keep * frame_bytes, frame_bytes.max(PROBE_PIECE));
    let keep = keep.min(room.saturating_sub(spare) / frame_bytes);
    if keep < 2 {
        return None;
    }
    let options = DecoderOptions::default().set_strict_mode(true).png_set_strip_to_8bit(true);
    let mut d = zune_png::PngDecoder::new_with_options(ZCursor::new(bytes), options);
    d.decode_headers().ok()?;
    if d.dimensions()? != (w, h) {
        return None;
    }
    let channels = match d.colorspace()? {
        ColorSpace::Luma => 1,
        ColorSpace::LumaA => 2,
        ColorSpace::RGB => 3,
        ColorSpace::RGBA => 4,
        _ => return None,
    };
    // The image so far, RGBA with straight alpha, starting fully transparent.
    let mut canvas: Vec<u8> = zeroed(frame_bytes)?;
    let mut frames: Vec<Vec<u32>> = Vec::new();
    frames.try_reserve_exact(keep).ok()?;
    let mut delays = Vec::with_capacity(keep);
    let mut index = 0;
    loop {
        d.decode_headers().ok()?;
        if !d.more_frames() || index == count {
            break;
        }
        let info = d.frame_info()?;
        let r = region(info.width, info.height, info.x_offset, info.y_offset, w, h)?;
        let raw = d.decode_raw().ok()?;
        if !info.is_part_of_seq {
            continue; // the default image, not part of the animation
        }
        let raw = raw.get(..r.w * r.h * channels)?;
        let dispose = match info.dispose_op {
            // On the first frame Previous means Background.
            DisposeOp::Previous if index == 0 => DisposeOp::Background,
            op => op,
        };
        let saved = match dispose {
            DisposeOp::Previous => Some(copy_region(&canvas, w, &r)?),
            _ => None,
        };
        paint(&mut canvas, w, &r, raw, channels, info.blend_op == BlendOp::Over);
        // Frames are kept in `keep` even groups; the first of each is shown for the whole group.
        let group = index * keep / count;
        if index == 0 || (index - 1) * keep / count != group {
            frames.push(flatten(&canvas, bg)?);
            delays.push(delay_ms(info.delay_num, info.delay_denom));
        } else if let Some(last) = delays.last_mut() {
            *last = last.saturating_add(delay_ms(info.delay_num, info.delay_denom));
        }
        match (dispose, saved) {
            (DisposeOp::Background, _) => {
                for y in r.y..r.y + r.h {
                    canvas[(y * w + r.x) * 4..(y * w + r.x + r.w) * 4].fill(0);
                }
            }
            (DisposeOp::Previous, Some(saved)) => {
                for (row, y) in saved.chunks_exact(r.w * 4).zip(r.y..) {
                    canvas[(y * w + r.x) * 4..(y * w + r.x + r.w) * 4].copy_from_slice(row);
                }
            }
            _ => {}
        }
        index += 1;
    }
    (frames.len() >= 2).then_some(Clip { width: w as u32, height: h as u32, frames, delays_ms: delays })
}

fn copy_region(canvas: &[u8], w: usize, r: &Region) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    out.try_reserve_exact(r.w * r.h * 4).ok()?;
    for y in r.y..r.y + r.h {
        out.extend_from_slice(&canvas[(y * w + r.x) * 4..(y * w + r.x + r.w) * 4]);
    }
    Some(out)
}

/// Puts the frame's pixels (`channels` bytes each) on the canvas, replacing or (`over`) alpha-blending.
fn paint(canvas: &mut [u8], w: usize, r: &Region, raw: &[u8], channels: usize, over: bool) {
    for (src_row, y) in raw.chunks_exact(r.w * channels).zip(r.y..) {
        let dst_row = &mut canvas[(y * w + r.x) * 4..(y * w + r.x + r.w) * 4];
        for (s, d) in src_row.chunks_exact(channels).zip(dst_row.chunks_exact_mut(4)) {
            let src = match *s {
                [l] => [l, l, l, 255],
                [l, a] => [l, l, l, a],
                [r, g, b] => [r, g, b, 255],
                [r, g, b, a] => [r, g, b, a],
                _ => return,
            };
            let sa = src[3] as u32;
            if !over || sa == 255 {
                d.copy_from_slice(&src);
            } else if sa > 0 {
                // Straight-alpha "over", all scaled by 255 * 255.
                let da = d[3] as u32 * (255 - sa);
                let a = sa * 255 + da;
                for i in 0..3 {
                    d[i] = ((src[i] as u32 * sa * 255 + d[i] as u32 * da + a / 2) / a) as u8;
                }
                d[3] = ((a + 127) / 255) as u8;
            }
        }
    }
}

/// The canvas over `bg` as XRGB pixels.
fn flatten(canvas: &[u8], bg: Rgb) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    out.try_reserve_exact(canvas.len() / 4).ok()?;
    let mix = |s: u8, b: u8, a: u32| (s as u32 * a + b as u32 * (255 - a) + 127) / 255;
    out.extend(canvas.chunks_exact(4).map(|p| {
        let a = p[3] as u32;
        mix(p[0], bg.0, a) << 16 | mix(p[1], bg.1, a) << 8 | mix(p[2], bg.2, a)
    }));
    Some(out)
}

fn check_size(w: usize, h: usize) -> Result<(), String> {
    if w > MAX_IMAGE_W as usize || h > MAX_IMAGE_H as usize {
        return Err(format!("image is {w}x{h}, at most {MAX_IMAGE_W}x{MAX_IMAGE_H} allowed"));
    }
    Ok(())
}

/// Converts decoded 8-bit pixels in `space` to RGBA.
fn to_rgba(w: usize, h: usize, space: ColorSpace, pixels: &[u8]) -> Result<Image, String> {
    let n = w * h;
    let channels = match space {
        ColorSpace::Luma => 1,
        ColorSpace::LumaA => 2,
        ColorSpace::RGB => 3,
        ColorSpace::RGBA => 4,
        other => return Err(format!("unsupported colour space {other:?}")),
    };
    if pixels.len() < n * channels {
        return Err("image data is shorter than its size".to_string());
    }
    let mut rgba = Vec::with_capacity(n * 4);
    for p in pixels[..n * channels].chunks_exact(channels) {
        rgba.extend_from_slice(&match *p {
            [l] => [l, l, l, 255],
            [l, a] => [l, l, l, a],
            [r, g, b] => [r, g, b, 255],
            [r, g, b, a] => [r, g, b, a],
            _ => unreachable!(),
        });
    }
    Ok(Image { width: w as u32, height: h as u32, rgba })
}

/// `img` scaled into a new `w` x `h` canvas filled with `bg` (bilinear). Meant to be called once
/// per output size, e.g. for the background.
pub fn scale_into(img: &Image, fit: Fit, w: u32, h: u32, bg: Rgb) -> Canvas {
    let mut c = Canvas::new(w, h, bg);
    if img.width == 0 || img.height == 0 {
        return c;
    }
    let (x, y, dw, dh) = placement(img.width, img.height, w, h, fit);
    let at = PxRect { x: x as i32, y: y as i32, w: dw as i32, h: dh as i32 };
    draw_image(&mut c, img, at);
    c
}

/// Where an `iw` x `ih` image goes on a `cw` x `ch` canvas placed as `fit` says: `(x, y, w, h)`,
/// centred, possibly larger than the canvas. The image must not be empty.
pub(crate) fn placement(iw: u32, ih: u32, cw: u32, ch: u32, fit: Fit) -> (i64, i64, i64, i64) {
    let (iw, ih, cw, ch) = (iw.max(1) as i64, ih.max(1) as i64, cw as i64, ch as i64);
    // Size of the drawn image; `wider` when its aspect ratio is wider than the canvas's.
    let wider = iw * ch > ih * cw;
    let (dw, dh) = match fit {
        Fit::Stretch => (cw, ch),
        Fit::Center => (iw, ih),
        // Fit matches the canvas on the image's long side, Fill on its short side.
        Fit::Fit | Fit::Fill if wider == (fit == Fit::Fit) => (cw, (ih * cw + iw / 2) / iw),
        Fit::Fit | Fit::Fill => ((iw * ch + ih / 2) / ih, ch),
    };
    ((cw - dw) / 2, (ch - dh) / 2, dw, dh)
}

/// Draws `img` scaled to `at` (bilinear), alpha-blended over the canvas.
pub fn draw_image(c: &mut Canvas, img: &Image, at: PxRect) {
    let Some((x0, x1, y0, y1)) = c.clip(at) else { return };
    if img.width == 0 || img.height == 0 || img.rgba.len() < img.width as usize * img.height as usize * 4 {
        return;
    }
    // Integer maths only, so every platform gives the same pixels.
    let xs: Vec<Sample> = (x0..x1).map(|x| Sample::new(x as i64 - at.x as i64, at.w as i64, img.width)).collect();
    for y in y0..y1 {
        let sy = Sample::new(y as i64 - at.y as i64, at.h as i64, img.height);
        let rows = [sy.i0 as usize * img.width as usize, sy.i1 as usize * img.width as usize];
        for (x, sx) in (x0..x1).zip(&xs) {
            // Bilinear weights out of 256 * 256, on premultiplied colour so transparent pixels don't bleed.
            let taps = [
                (rows[0] + sx.i0 as usize, (256 - sx.f) * (256 - sy.f)),
                (rows[0] + sx.i1 as usize, sx.f * (256 - sy.f)),
                (rows[1] + sx.i0 as usize, (256 - sx.f) * sy.f),
                (rows[1] + sx.i1 as usize, sx.f * sy.f),
            ];
            let (mut a, mut r, mut g, mut b) = (0u64, 0u64, 0u64, 0u64);
            for (i, wt) in taps {
                let p = &img.rgba[i * 4..i * 4 + 4];
                let wa = wt as u64 * p[3] as u64;
                a += wa;
                r += wa * p[0] as u64;
                g += wa * p[1] as u64;
                b += wa * p[2] as u64;
            }
            if a == 0 {
                continue;
            }
            let colour = |v: u64| ((v + a / 2) / a) as u8;
            c.blend(x, y, Rgb(colour(r), colour(g), colour(b)), ((a + 32768) >> 16) as u8);
        }
    }
}

/// Where destination pixel `d` of `len` samples a source axis of `size` pixels: the two source
/// pixels around it and the weight `f` (0-256) of the second.
struct Sample {
    i0: u32,
    i1: u32,
    f: u32,
}

impl Sample {
    fn new(d: i64, len: i64, size: u32) -> Sample {
        let size = size as i128;
        // Source position of the pixel centre, in 1/256 pixel: ((d + 0.5) * size / len - 0.5) * 256.
        let pos = ((2 * d as i128 + 1) * size * 256 / (2 * len as i128) - 128).clamp(0, (size - 1) * 256);
        let i0 = pos >> 8;
        Sample { i0: i0 as u32, i1: (i0 + 1).min(size - 1) as u32, f: (pos & 255) as u32 }
    }
}

/// [`draw_image`] faded: `alpha` 0-255 scales the image's own alpha (255 draws exactly as
/// `draw_image`, 0 draws nothing).
pub fn draw_image_alpha(c: &mut Canvas, img: &Image, at: PxRect, alpha: u8) {
    match alpha {
        0 => {}
        255 => draw_image(c, img, at),
        _ => {
            let Some((x0, x1, y0, y1)) = c.clip(at) else { return };
            if img.width == 0 || img.height == 0 || img.rgba.len() < img.width as usize * img.height as usize * 4 {
                return;
            }
            let xs: Vec<Sample> = (x0..x1).map(|x| Sample::new(x as i64 - at.x as i64, at.w as i64, img.width)).collect();
            for y in y0..y1 {
                let sy = Sample::new(y as i64 - at.y as i64, at.h as i64, img.height);
                let rows = [sy.i0 as usize * img.width as usize, sy.i1 as usize * img.width as usize];
                for (x, sx) in (x0..x1).zip(&xs) {
                    let taps = [
                        (rows[0] + sx.i0 as usize, (256 - sx.f) * (256 - sy.f)),
                        (rows[0] + sx.i1 as usize, sx.f * (256 - sy.f)),
                        (rows[1] + sx.i0 as usize, (256 - sx.f) * sy.f),
                        (rows[1] + sx.i1 as usize, sx.f * sy.f),
                    ];
                    let (mut a, mut r, mut g, mut b) = (0u64, 0u64, 0u64, 0u64);
                    for (i, wt) in taps {
                        let p = &img.rgba[i * 4..i * 4 + 4];
                        let wa = wt as u64 * p[3] as u64;
                        a += wa;
                        r += wa * p[0] as u64;
                        g += wa * p[1] as u64;
                        b += wa * p[2] as u64;
                    }
                    if a == 0 {
                        continue;
                    }
                    let colour = |v: u64| ((v + a / 2) / a) as u8;
                    let cover = ((a + 32768) >> 16) * alpha as u64 / 255;
                    c.blend(x, y, Rgb(colour(r), colour(g), colour(b)), cover as u8);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{parse_theme, MAX_IMAGE_BYTES};
    use std::path::Path;

    const BLACK: Rgb = Rgb(0, 0, 0);
    const RED: Rgb = Rgb(255, 0, 0);
    const BLUE: Rgb = Rgb(0, 0, 255);

    fn fixture(name: &str) -> Option<Vec<u8>> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)).ok()
    }

    /// A theme using the fixtures: DejaVu as "Main", rgb4x4.png as background, icons for the others.
    fn theme(background: &str, icons: &[(&str, &str)]) -> Theme {
        let icons: String = icons.iter().map(|(c, f)| format!("\"{c}\": \"{f}\"")).collect::<Vec<_>>().join(",");
        parse_theme(&format!(
            r##"{{
            "version": 1,
            "background": {{ "image": "{background}", "fit": "fill", "color": "#000000", "dim": 0 }},
            "fonts": [ {{ "file": "DejaVuSans.ttf", "family": "Main" }} ],
            "menu": {{
                "rect": {{ "x": {{"pct": 0.0, "px": 0}}, "y": {{"pct": 0.0, "px": 0}},
                          "w": {{"pct": 100.0, "px": 0}}, "h": {{"pct": 100.0, "px": 0}} }},
                "layout": "list", "item_height": 40, "spacing": 4, "font": "Main", "size": 20,
                "color": "#ffffff", "selected_color": "#000000",
                "highlight": {{ "color": "#ffcc00", "opacity": 100, "radius": 0, "padding": 0 }},
                "panel": null, "icon_size": 32, "show_icons": true
            }},
            "title": null, "countdown": null,
            "icons": {{ {icons} }}
        }}"##
        ))
        .unwrap()
    }

    fn px(img: &Image, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * img.width + x) * 4) as usize;
        img.rgba[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn loads_fixtures() {
        let t = theme("rgb4x4.png", &[("windows", "solid4x4.jpg"), ("linux", "rgba2x2.png"), ("arch", "rgb4x4.png")]);
        let (a, problems) = Assets::load(&t, &fixture);
        assert_eq!(problems, []);
        assert!(a.has_font("Main"));
        assert!(!a.has_font("Other"));
        let bg = a.image("rgb4x4.png").unwrap();
        assert_eq!((bg.width, bg.height, bg.rgba.len()), (4, 4, 64));
        assert_eq!(px(bg, 0, 0), [255, 0, 0, 255]);
        assert_eq!(px(bg, 3, 0), [0, 255, 0, 255]);
        assert_eq!(px(bg, 0, 3), [0, 0, 255, 255]);
        assert_eq!(px(bg, 3, 3), [255, 255, 255, 255]);
        let jpg = a.image("solid4x4.jpg").unwrap();
        assert_eq!((jpg.width, jpg.height), (4, 4));
        let [r, g, b, alpha] = px(jpg, 2, 1);
        let close = |v: u8, want: u8| v.abs_diff(want) <= 4;
        assert!(close(r, 32) && close(g, 128) && close(b, 224) && alpha == 255, "{:?}", px(jpg, 2, 1));
        let rgba = a.image("rgba2x2.png").unwrap();
        assert_eq!(rgba.rgba, [255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 255, 255, 255, 64]);
        assert!(a.image("nope.png").is_none());
    }

    #[test]
    fn striped_video_background_draws_through_the_parallel_set() {
        use crate::par::tests::Counting;
        use crate::video::tests::{nvid2, strips_of};
        use core::sync::atomic::Ordering;
        let t = theme("v.nvid", &[]);
        let video = nvid2(32, 32, 100, 4, &[strips_of(32, 32, 4, 0), strips_of(32, 32, 4, 50)]);
        let read = |name: &str| if name == "v.nvid" { Some(video.clone()) } else { fixture(name) };
        let (mut a, problems) = Assets::load(&t, &read);
        assert_eq!(problems, []);
        assert!(a.moves("v.nvid"));
        let counting: &'static Counting = Box::leak(Box::new(Counting::new(2)));
        a.set_parallel(counting);
        let mut c = Canvas::new(64, 64, BLACK);
        a.draw_moving(&mut c, "v.nvid", 100, Fit::Fill, BLACK, 0);
        // Strips decoded, then dimmed, then scaled: three runs.
        assert_eq!(counting.runs.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn missing_image_is_problem() {
        let t = theme("missing.png", &[("windows", "gone.jpg"), ("linux", "rgba2x2.png")]);
        let (a, problems) = Assets::load(&t, &fixture);
        let paths: Vec<_> = problems.iter().map(|p| p.path.as_str()).collect();
        assert_eq!(paths, ["background.image", "icons.windows"]);
        assert!(problems[0].message.contains("missing.png"), "{}", problems[0].message);
        assert!(a.image("missing.png").is_none());
        assert!(a.image("rgba2x2.png").is_some(), "other images still load");
        assert!(a.has_font("Main"));
    }

    #[test]
    fn oversized_font_refused() {
        let t = theme("rgb4x4.png", &[]);
        let read = |name: &str| {
            if name.ends_with(".ttf") {
                let mut f = fixture(name).unwrap();
                f.resize(crate::theme::MAX_FONT_BYTES + 1, 0);
                Some(f)
            } else {
                fixture(name)
            }
        };
        let (a, problems) = Assets::load(&t, &read);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].path, "fonts[0].file");
        assert!(problems[0].message.contains("MB"), "{}", problems[0].message);
        assert!(!a.has_font("Main"));
    }

    /// A file the reader refused because of its size says so, not "not found".
    #[test]
    fn files_too_big_to_read_are_problems_saying_so() {
        let t = theme("rgb4x4.png", &[("windows", "solid4x4.jpg")]);
        let big = (MAX_IMAGE_BYTES as u64) * 50;
        let read = |name: &str| match name {
            "DejaVuSans.ttf" | "solid4x4.jpg" => Err(Unread::TooBig(big)),
            _ => fixture(name).ok_or(Unread::Missing),
        };
        let (a, problems) = Assets::load_checked(&t, &read);
        let found: Vec<(&str, &str)> = problems.iter().map(|p| (p.path.as_str(), p.message.as_str())).collect();
        assert_eq!(found.len(), 2, "{found:?}");
        let message = |path: &str| found.iter().find(|(p, _)| *p == path).map(|(_, m)| *m).unwrap();
        assert_eq!(message("fonts[0].file"), format!("font file \"DejaVuSans.ttf\" is too big: {big} bytes, at most 20 MB allowed"));
        assert_eq!(message("icons.windows"), format!("cannot load image \"solid4x4.jpg\": file is too big: {big} bytes, at most 20 MB allowed"));
        assert!(!a.has_font("Main") && a.image("solid4x4.jpg").is_none() && a.image("rgb4x4.png").is_some());
        // Missing stays "not found".
        let (_, problems) = Assets::load_checked(&t, &|name: &str| if name == "rgb4x4.png" { Err(Unread::Missing) } else { fixture(name).ok_or(Unread::Missing) });
        assert_eq!(problems[0].message, "image file \"rgb4x4.png\" not found");
    }

    /// Once the background is scaled into a frame its decoded pixels can go, unless an icon uses
    /// the same file.
    #[test]
    fn release_background_keeps_icons() {
        let t = theme("rgb4x4.png", &[("windows", "solid4x4.jpg")]);
        let (mut a, _) = Assets::load(&t, &fixture);
        a.release_background(&t);
        assert!(a.image("rgb4x4.png").is_none());
        assert!(a.image("solid4x4.jpg").is_some() && a.has_font("Main"));
        let shared = theme("rgb4x4.png", &[("linux", "rgb4x4.png")]);
        let (mut a, _) = Assets::load(&shared, &fixture);
        a.release_background(&shared);
        assert!(a.image("rgb4x4.png").is_some(), "still an icon");
    }

    /// Button and label images load like icons; one that fails is a problem at its own path, and
    /// releasing the background keeps one that is also the background.
    #[test]
    fn button_and_label_images_load() {
        let mut t = theme("rgb4x4.png", &[]);
        let mut v: serde_json::Value = serde_json::to_value(&t).unwrap();
        let rect = serde_json::json!({ "x": {"pct": 0.0, "px": 0}, "y": {"pct": 0.0, "px": 0}, "w": {"pct": 0.0, "px": 10}, "h": {"pct": 0.0, "px": 10} });
        let b = serde_json::json!({ "color": "#000000", "opacity": 0, "radius": 0, "padding": 0 });
        v["buttons"] = serde_json::json!([
            { "rect": rect, "image": "solid4x4.jpg", "font": "Main", "size": 10, "color": "#ffffff", "box": b, "focus_color": "#ffffff", "focus_box": b, "action": { "kind": "restart" } },
            { "rect": rect, "image": "gone.png", "font": "Main", "size": 10, "color": "#ffffff", "box": b, "focus_color": "#ffffff", "focus_box": b, "action": { "kind": "restart" } }
        ]);
        v["labels"] = serde_json::json!([{ "rect": rect, "image": "rgb4x4.png", "font": "Main", "size": 10, "color": "#ffffff", "align": "left" }]);
        t = parse_theme(&v.to_string()).unwrap();
        let (mut a, problems) = Assets::load(&t, &fixture);
        assert_eq!(problems.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), ["buttons[1].image"]);
        assert!(a.image("solid4x4.jpg").is_some());
        a.release_background(&t);
        assert!(a.image("rgb4x4.png").is_some(), "the label shows it");
    }

    #[test]
    fn unloadable_font_is_problem() {
        let t = theme("rgb4x4.png", &[]);
        let read = |name: &str| if name.ends_with(".ttf") { Some(b"not a font".to_vec()) } else { fixture(name) };
        let (a, problems) = Assets::load(&t, &read);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].path, "fonts[0].file");
        assert!(!a.has_font("Main"));
        let (a, problems) = Assets::load(&t, &|name: &str| if name.ends_with(".ttf") { None } else { fixture(name) });
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].path, "fonts[0].file");
        assert!(!a.has_font("Main"));
    }

    /// PNG chunk checksum (CRC-32, IEEE).
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    /// A zlib stream of one stored (uncompressed) block holding `rows`, each after a 0 filter byte.
    fn zlib_stored<R: AsRef<[u8]>>(rows: &[R]) -> Vec<u8> {
        let raw: Vec<u8> = rows.iter().flat_map(|r| std::iter::once(0).chain(r.as_ref().iter().copied())).collect();
        let (mut s1, mut s2) = (1u32, 0u32);
        for &b in &raw {
            s1 = (s1 + b as u32) % 65521;
            s2 = (s2 + s1) % 65521;
        }
        let mut z = vec![0x78, 0x01, 0x01];
        z.extend_from_slice(&(raw.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(raw.len() as u16)).to_le_bytes());
        z.extend_from_slice(&raw);
        z.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
        z
    }

    fn ihdr(w: u32, h: u32, depth: u8, colour_type: u8) -> Vec<u8> {
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[depth, colour_type, 0, 0, 0]);
        ihdr
    }

    /// A PNG with an uncompressed (stored) zlib stream; `rows` are the raw scanlines without filter bytes.
    fn make_png(w: u32, h: u32, colour_type: u8, depth: u8, extra: &[(&[u8; 4], Vec<u8>)], rows: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut out, b"IHDR", &ihdr(w, h, depth, colour_type));
        for (kind, data) in extra {
            chunk(&mut out, kind, data);
        }
        chunk(&mut out, b"IDAT", &zlib_stored(rows));
        chunk(&mut out, b"IEND", &[]);
        out
    }

    /// One APNG frame: its region, delay `num / den` s, dispose and blend ops, and its pixels
    /// (`bpp` bytes each, row by row).
    struct Fr {
        w: u32,
        h: u32,
        x: u32,
        y: u32,
        num: u16,
        den: u16,
        dispose: u8,
        blend: u8,
        px: Vec<u8>,
    }

    #[allow(clippy::too_many_arguments)]
    fn fr(w: u32, h: u32, x: u32, y: u32, delay_ms: u16, dispose: u8, blend: u8, px: Vec<u8>) -> Fr {
        Fr { w, h, x, y, num: delay_ms, den: 1000, dispose, blend, px }
    }

    /// An APNG of `colour_type` (8 bits); `default` is a still image shown by plain PNG viewers and
    /// not part of the animation; without it the first frame is the IDAT.
    fn make_apng(w: u32, h: u32, colour_type: u8, default: Option<Vec<u8>>, frames: &[Fr]) -> Vec<u8> {
        let bpp = match colour_type {
            0 => 1,
            4 => 2,
            2 => 3,
            _ => 4,
        };
        let rows = |fw: u32, px: &[u8]| -> Vec<Vec<u8>> { px.chunks((fw as usize).saturating_mul(bpp).clamp(1, px.len().max(1))).map(<[u8]>::to_vec).collect() };
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut out, b"IHDR", &ihdr(w, h, 8, colour_type));
        let mut actl = (frames.len() as u32).to_be_bytes().to_vec();
        actl.extend_from_slice(&0u32.to_be_bytes());
        chunk(&mut out, b"acTL", &actl);
        if let Some(px) = &default {
            chunk(&mut out, b"IDAT", &zlib_stored(&rows(w, px)));
        }
        let mut seq = 0u32;
        for (i, f) in frames.iter().enumerate() {
            let mut fctl = seq.to_be_bytes().to_vec();
            seq += 1;
            for v in [f.w, f.h, f.x, f.y] {
                fctl.extend_from_slice(&v.to_be_bytes());
            }
            fctl.extend_from_slice(&f.num.to_be_bytes());
            fctl.extend_from_slice(&f.den.to_be_bytes());
            fctl.extend_from_slice(&[f.dispose, f.blend]);
            chunk(&mut out, b"fcTL", &fctl);
            let z = zlib_stored(&rows(f.w, &f.px));
            if i == 0 && default.is_none() {
                chunk(&mut out, b"IDAT", &z);
            } else {
                let mut fdat = seq.to_be_bytes().to_vec();
                seq += 1;
                fdat.extend_from_slice(&z);
                chunk(&mut out, b"fdAT", &fdat);
            }
        }
        chunk(&mut out, b"IEND", &[]);
        out
    }

    const BGC: Rgb = Rgb(0x10, 0x20, 0x30);
    const BGX: u32 = 0x102030;

    #[test]
    fn apng_frames_are_composited_over_the_background() {
        let f0 = vec![255, 0, 0, 255, 9, 9, 9, 0, 0, 0, 255, 128, 0, 255, 0, 255];
        let png = make_apng(2, 2, 6, None, &[
            Fr { w: 2, h: 2, x: 0, y: 0, num: 1, den: 10, dispose: 0, blend: 0, px: f0 },
            // Over: white on the bottom right.
            Fr { w: 1, h: 1, x: 1, y: 1, num: 0, den: 0, dispose: 0, blend: 1, px: vec![255, 255, 255, 255] },
            // Source: a transparent pixel replaces the red.
            Fr { w: 1, h: 1, x: 0, y: 0, num: 1, den: 100, dispose: 0, blend: 0, px: vec![0, 0, 0, 0] },
            // Over with a transparent pixel changes nothing; 7/0 is 7/100 s.
            Fr { w: 1, h: 1, x: 1, y: 0, num: 7, den: 0, dispose: 0, blend: 1, px: vec![255, 255, 255, 0] },
        ]);
        let clip = decode_clip(&png, BGC).expect("animated");
        assert_eq!((clip.width, clip.height), (2, 2));
        // Blue at alpha 128 over the background colour.
        let half_blue = 0x081098;
        assert_eq!(clip.frames, [
            vec![0xff0000, BGX, half_blue, 0x00ff00],
            vec![0xff0000, BGX, half_blue, 0xffffff],
            vec![BGX, BGX, half_blue, 0xffffff],
            vec![BGX, BGX, half_blue, 0xffffff],
        ]);
        // 1/10 s; a zero delay shows 100 ms; 1/100 s is raised to 20 ms; a zero denominator means 1/100.
        assert_eq!(clip.delays_ms, [100, 100, 20, 70]);
        // The still image is the first frame, as before.
        let still = decode_image(&png).unwrap();
        assert_eq!(&still.rgba[..4], [255, 0, 0, 255]);
    }

    #[test]
    fn apng_dispose_ops() {
        let red = [255, 0, 0, 255].repeat(4);
        let png = make_apng(2, 2, 6, None, &[
            fr(2, 2, 0, 0, 100, 0, 0, red),
            // White top left, cleared to transparent afterwards.
            fr(1, 1, 0, 0, 100, 1, 0, vec![255, 255, 255, 255]),
            // Green top right, put back to red afterwards.
            fr(1, 1, 1, 0, 100, 2, 0, vec![0, 255, 0, 255]),
            fr(1, 1, 1, 1, 100, 0, 0, vec![0, 0, 255, 255]),
        ]);
        let clip = decode_clip(&png, BGC).unwrap();
        let (r, w, g, b) = (0xff0000, 0xffffff, 0x00ff00, 0x0000ff);
        assert_eq!(clip.frames, [vec![r, r, r, r], vec![w, r, r, r], vec![BGX, g, r, r], vec![BGX, r, r, b]]);
        // Previous on the first frame counts as Background.
        let png = make_apng(1, 1, 6, None, &[fr(1, 1, 0, 0, 100, 2, 0, vec![255, 0, 0, 255]), fr(1, 1, 0, 0, 100, 0, 1, vec![0, 0, 0, 0])]);
        assert_eq!(decode_clip(&png, BGC).unwrap().frames, [vec![r], vec![BGX]]);
    }

    #[test]
    fn apng_default_image_and_other_colour_types() {
        // A still default image before the animation is not one of its frames.
        let png = make_apng(1, 2, 0, Some(vec![0, 0]), &[fr(1, 2, 0, 0, 50, 0, 0, vec![10, 20]), fr(1, 1, 0, 1, 50, 0, 0, vec![30])]);
        let clip = decode_clip(&png, BGC).unwrap();
        assert_eq!(clip.frames, [vec![0x0a0a0a, 0x141414], vec![0x0a0a0a, 0x1e1e1e]]);
        assert_eq!(decode_image(&png).unwrap().rgba, [0, 0, 0, 255, 0, 0, 0, 255]);
        // RGB and grey + alpha.
        let png = make_apng(1, 1, 2, None, &[fr(1, 1, 0, 0, 50, 0, 0, vec![1, 2, 3]), fr(1, 1, 0, 0, 50, 0, 0, vec![4, 5, 6])]);
        assert_eq!(decode_clip(&png, BGC).unwrap().frames, [vec![0x010203], vec![0x040506]]);
        let png = make_apng(1, 1, 4, None, &[fr(1, 1, 0, 0, 50, 0, 0, vec![200, 255]), fr(1, 1, 0, 0, 50, 0, 0, vec![200, 0])]);
        assert_eq!(decode_clip(&png, BGC).unwrap().frames, [vec![0xc8c8c8], vec![BGX]]);
    }

    #[test]
    fn stills_are_not_clips() {
        assert!(decode_clip(&fixture("rgb4x4.png").unwrap(), BGC).is_none());
        assert!(decode_clip(&fixture("solid4x4.jpg").unwrap(), BGC).is_none());
        let one = make_apng(1, 1, 6, None, &[fr(1, 1, 0, 0, 50, 0, 0, vec![1, 2, 3, 255])]);
        assert!(decode_clip(&one, BGC).is_none());
        assert!(decode_image(&one).is_ok());
    }

    /// No more than `cap` bytes of frames, memory to spare.
    fn capped(png: &[u8], cap: usize) -> Option<Clip> {
        decode_clip_limited(png, BGC, ClipLimits { bytes: cap, pixels: u64::MAX }, &mut |want, _| want)
    }

    /// Memory for frames, the work while decoding and what the boot screen needs after it: a
    /// small machine keeps fewer frames, or the still image, never runs out.
    #[test]
    fn apng_frames_fit_the_memory_left() {
        let frames: Vec<Fr> = (0..4u8).map(|i| fr(2, 2, 0, 0, 100 * (i as u16 + 1), 0, 0, [i, 0, 0, 255].repeat(4))).collect();
        let png = make_apng(2, 2, 6, None, &frames);
        let frame = |i: u32| vec![i << 16; 4];
        let limits = ClipLimits { bytes: MAX_CLIP_BYTES, pixels: u64::MAX };
        let needed = |frames: usize| CLIP_HEADROOM_BYTES + (CLIP_WORK_FRAMES + frames) * 16;
        let with_free = |free: usize| decode_clip_limited(&png, BGC, limits, &mut |want, _| want.min(free));
        assert_eq!(with_free(needed(4)).unwrap().frames.len(), 4);
        let three = with_free(needed(3) + 15).unwrap();
        assert_eq!((three.frames, three.delays_ms), (vec![frame(0), frame(2), frame(3)], vec![300, 300, 400]));
        assert!(with_free(needed(2) - 1).is_none(), "not even two frames: the still image");
        assert!(with_free(0).is_none());
        // The probe is asked in pieces no smaller than a frame.
        let mut pieces = Vec::new();
        decode_clip_limited(&png, BGC, limits, &mut |want, piece| {
            pieces.push(piece);
            want
        });
        assert!(!pieces.is_empty() && pieces.iter().all(|&p| p >= 16));
        // The real probe finds a little memory free and gives it back.
        assert_eq!(free_bytes(3 << 20, 1 << 20), 3 << 20);
        assert_eq!(free_bytes(0, 16), 0);
    }

    /// Decoding stops after a set number of pixels, so a small file of many large, highly
    /// compressed frames cannot keep the PC decoding for minutes at every boot.
    #[test]
    fn apng_decoding_work_is_bounded() {
        let frames: Vec<Fr> = (0..4u8).map(|i| fr(2, 2, 0, 0, 100 * (i as u16 + 1), 0, 0, [i, 0, 0, 255].repeat(4))).collect();
        let png = make_apng(2, 2, 6, None, &frames);
        let with_pixels = |pixels: u64| decode_clip_limited(&png, BGC, ClipLimits { bytes: MAX_CLIP_BYTES, pixels }, &mut |want, _| want);
        // 4 pixels a frame: the first three frames, the loop shorter.
        let three = with_pixels(12).unwrap();
        assert_eq!((three.frames.len(), three.delays_ms), (3, vec![100, 200, 300]));
        assert_eq!(with_pixels(16).unwrap().frames.len(), 4);
        assert!(with_pixels(7).is_none(), "one frame is the still image");
        // Small frames count by their own size.
        let small = make_apng(2, 2, 6, None, &[fr(2, 2, 0, 0, 100, 0, 0, vec![7; 16]), fr(1, 1, 1, 1, 100, 0, 0, vec![9; 4]), fr(1, 1, 0, 0, 100, 0, 0, vec![9; 4])]);
        let clip = decode_clip_limited(&small, BGC, ClipLimits { bytes: MAX_CLIP_BYTES, pixels: 6 }, &mut |want, _| want).unwrap();
        assert_eq!(clip.frames.len(), 3);
    }

    #[test]
    fn apng_frames_dropped_evenly_past_the_cap() {
        let frames: Vec<Fr> = (0..4u8).map(|i| fr(2, 2, 0, 0, 100 * (i as u16 + 1), 0, 0, [i, 0, 0, 255].repeat(4))).collect();
        let png = make_apng(2, 2, 6, None, &frames);
        let frame = |i: u32| vec![i << 16; 4];
        let all = capped(&png, 64).unwrap();
        assert_eq!((all.frames.len(), all.delays_ms), (4, vec![100, 200, 300, 400]));
        // 16 bytes a frame: room for two, then three.
        let two = capped(&png, 47).unwrap();
        assert_eq!((two.frames, two.delays_ms), (vec![frame(0), frame(2)], vec![300, 700]));
        let three = capped(&png, 48).unwrap();
        assert_eq!((three.frames, three.delays_ms), (vec![frame(0), frame(2), frame(3)], vec![300, 300, 400]));
        // Fewer than two: the still image.
        assert!(capped(&png, 31).is_none());
    }

    #[test]
    fn hostile_apngs_do_not_panic() {
        let good = make_apng(2, 2, 6, None, &[fr(2, 2, 0, 0, 100, 0, 0, vec![7; 16]), fr(1, 1, 1, 1, 100, 1, 1, vec![9; 4])]);
        assert!(decode_clip(&good, BGC).is_some());
        for n in 0..good.len() {
            let _ = decode_clip(&good[..n], BGC);
        }
        // A frame outside the image, or vast, or empty.
        for (w, h, x, y) in [(2, 2, 1, 0), (1, 1, 2, 0), (u32::MAX, 1, 0, 0), (1, u32::MAX, 0, 0), (1, 1, u32::MAX, u32::MAX), (0, 1, 0, 0)] {
            let png = make_apng(2, 2, 6, None, &[fr(2, 2, 0, 0, 100, 0, 0, vec![7; 16]), Fr { w, h, x, y, num: 1, den: 1, dispose: 0, blend: 0, px: vec![9; 4] }]);
            assert!(decode_clip(&png, BGC).is_none(), "{w}x{h}+{x}+{y}");
        }
        // Frame data shorter than the frame.
        let png = make_apng(2, 2, 6, None, &[fr(2, 2, 0, 0, 100, 0, 0, vec![7; 16]), fr(2, 2, 0, 0, 100, 0, 0, vec![9; 4])]);
        assert!(decode_clip(&png, BGC).is_none());
        // An image larger than allowed.
        let mut big = good.clone();
        big[16..20].copy_from_slice(&5000u32.to_be_bytes());
        let crc = crc32(&big[12..29]).to_be_bytes();
        big[29..33].copy_from_slice(&crc);
        assert!(decode_clip(&big, BGC).is_none());
        // Many tiny frames are capped.
        let many: Vec<Fr> = (0..3000).map(|_| fr(1, 1, 0, 0, 20, 0, 0, vec![1, 2, 3, 255])).collect();
        let clip = decode_clip(&make_apng(1, 1, 6, None, &many), BGC).unwrap();
        assert_eq!(clip.frames.len(), MAX_CLIP_FRAMES);
        assert_eq!(clip.delays_ms.iter().sum::<u32>(), 3000 * 20);
    }

    #[test]
    fn animated_background_loads_as_a_clip() {
        let png = make_apng(2, 1, 6, None, &[fr(2, 1, 0, 0, 100, 0, 0, [255, 0, 0, 255].repeat(2)), fr(2, 1, 0, 0, 100, 0, 0, [0, 0, 255, 255].repeat(2))]);
        let read = |name: &str| if name.ends_with(".apng") { Some(png.clone()) } else { fixture(name) };
        let t = theme("anim.apng", &[("windows", "icon.apng")]);
        let (mut a, problems) = Assets::load(&t, &read);
        assert_eq!(problems, []);
        let clip = a.clip("anim.apng").expect("clip");
        assert_eq!(clip.frames, [vec![0xff0000; 2], vec![0x0000ff; 2]]);
        assert_eq!(a.image("anim.apng").unwrap().rgba, [255, 0, 0, 255].repeat(2), "the first frame");
        // Icons stay still.
        assert!(a.clip("icon.apng").is_none() && a.image("icon.apng").is_some());
        assert!(a.clip("rgb4x4.png").is_none());
        // Releasing the background frees the still image; the clip is still drawn every frame.
        a.release_background(&t);
        assert!(a.image("anim.apng").is_none());
        assert!(a.clip("anim.apng").is_some());
        // A still background has no clip.
        let (a, _) = Assets::load(&theme("rgb4x4.png", &[]), &fixture);
        assert!(a.clip("rgb4x4.png").is_none());
    }

    #[test]
    fn png_palette_grey_and_16_bit() {
        // Palette with a transparent entry.
        let plte = vec![255, 0, 0, 0, 0, 255];
        let trns = vec![255, 0];
        let png = make_png(2, 1, 3, 8, &[(b"PLTE", plte), (b"tRNS", trns)], &[vec![0, 1]]);
        let img = decode_image(&png).unwrap();
        assert_eq!(img.rgba, [255, 0, 0, 255, 0, 0, 255, 0]);
        // Grey and grey + alpha.
        let img = decode_image(&make_png(2, 1, 0, 8, &[], &[vec![10, 200]])).unwrap();
        assert_eq!(img.rgba, [10, 10, 10, 255, 200, 200, 200, 255]);
        let img = decode_image(&make_png(1, 1, 4, 8, &[], &[vec![70, 128]])).unwrap();
        assert_eq!(img.rgba, [70, 70, 70, 128]);
        // 16 bits per channel is cut to 8.
        let img = decode_image(&make_png(1, 1, 2, 16, &[], &[vec![0xff, 0xff, 0x80, 0x00, 0x00, 0x00]])).unwrap();
        assert_eq!(img.rgba, [255, 128, 0, 255]);
    }

    #[test]
    fn oversized_image_refused() {
        // A valid PNG whose header says 4000x10.
        let mut png = fixture("rgb4x4.png").unwrap();
        png[16..20].copy_from_slice(&4000u32.to_be_bytes());
        png[20..24].copy_from_slice(&10u32.to_be_bytes());
        let crc = crc32(&png[12..29]).to_be_bytes();
        png[29..33].copy_from_slice(&crc);
        let err = decode_image(&png).unwrap_err();
        assert!(err.contains("4000x10"), "{err}");
        let t = theme("big.png", &[]);
        let (a, problems) = Assets::load(&t, &|name: &str| if name == "big.png" { Some(png.clone()) } else { fixture(name) });
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].path, "background.image");
        assert!(a.image("big.png").is_none());
        // Too many bytes is refused before decoding.
        let mut huge = fixture("rgb4x4.png").unwrap();
        huge.resize(MAX_IMAGE_BYTES + 1, 0);
        assert!(decode_image(&huge).unwrap_err().contains("MB"));
        // A JPEG's size comes from its own header.
        let mut jpg = fixture("solid4x4.jpg").unwrap();
        let sof = jpg.windows(2).position(|w| w == [0xFF, 0xC0]).expect("baseline SOF0");
        jpg[sof + 5..sof + 7].copy_from_slice(&3000u16.to_be_bytes()); // height
        jpg[sof + 7..sof + 9].copy_from_slice(&4000u16.to_be_bytes()); // width
        let err = decode_image(&jpg).unwrap_err();
        assert!(err.contains("4000x3000"), "{err}");
    }

    #[test]
    fn corrupt_png_is_problem_not_panic() {
        let png = fixture("rgb4x4.png").unwrap();
        for n in [0, 4, 8, 20, 33, 40, png.len() - 13, png.len() - 1] {
            assert!(decode_image(&png[..n]).is_err(), "{n} bytes");
        }
        let jpg = fixture("solid4x4.jpg").unwrap();
        for n in [0, 3, 50, jpg.len() / 2] {
            assert!(decode_image(&jpg[..n]).is_err(), "jpeg {n} bytes");
        }
        assert!(decode_image(b"GIF89a....").unwrap_err().contains("PNG or JPEG"));
        let t = theme("bad.png", &[]);
        let (_, problems) = Assets::load(&t, &|name: &str| if name == "bad.png" { Some(png[..40].to_vec()) } else { fixture(name) });
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].path, "background.image");
    }

    #[test]
    fn png_alpha_blends() {
        let img = decode_image(&fixture("rgba2x2.png").unwrap()).unwrap();
        let mut c = Canvas::new(2, 2, BLACK);
        draw_image(&mut c, &img, PxRect { x: 0, y: 0, w: 2, h: 2 });
        assert_eq!(c.get(0, 0), RED);
        assert_eq!(c.get(1, 0), Rgb(0, 128, 0), "half-transparent green over black");
        assert_eq!(c.get(0, 1), BLACK, "fully transparent leaves the canvas");
        assert_eq!(c.get(1, 1), Rgb(64, 64, 64));
        // Off-canvas and empty targets are ignored.
        draw_image(&mut c, &img, PxRect { x: -10, y: -10, w: 4, h: 4 });
        draw_image(&mut c, &img, PxRect { x: 0, y: 0, w: 0, h: 5 });
        draw_image(&mut c, &img, PxRect { x: i32::MIN, y: i32::MIN, w: i32::MAX, h: i32::MAX });
        assert_eq!(c.get(0, 1), BLACK);
    }

    #[test]
    fn draw_image_scales_bilinear() {
        // 2x1 red|blue scaled to 4x1: ends keep their colour, the middle mixes.
        let img = Image { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 255] };
        let mut c = Canvas::new(4, 1, BLACK);
        draw_image(&mut c, &img, PxRect { x: 0, y: 0, w: 4, h: 1 });
        assert_eq!(c.get(0, 0), RED);
        assert_eq!(c.get(3, 0), BLUE);
        let Rgb(r, _, b) = c.get(1, 0);
        assert!(r > b && b > 0, "{:?}", c.get(1, 0));
        let Rgb(r, _, b) = c.get(2, 0);
        assert!(b > r && r > 0, "{:?}", c.get(2, 0));
        // Transparent pixels do not bleed their colour into opaque neighbours.
        let img = Image { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 255, 0, 0] };
        let mut c = Canvas::new(4, 1, BLACK);
        draw_image(&mut c, &img, PxRect { x: 0, y: 0, w: 4, h: 1 });
        let Rgb(r, g, _) = c.get(1, 0);
        assert!(r > 0 && g == 0, "{:?}", c.get(1, 0));
    }

    #[test]
    fn scale_fill_fit_center_stretch() {
        // 4x4 image: left half red, right half blue.
        let mut rgba = Vec::new();
        for _y in 0..4 {
            for x in 0..4 {
                rgba.extend_from_slice(if x < 2 { &[255, 0, 0, 255] } else { &[0, 0, 255, 255] });
            }
        }
        let img = Image { width: 4, height: 4, rgba };
        let bg = Rgb(0, 200, 0);

        // Stretch: fills 8x4, left red, right blue.
        let c = scale_into(&img, Fit::Stretch, 8, 4, bg);
        assert_eq!((c.width, c.height), (8, 4));
        assert_eq!((c.get(0, 0), c.get(7, 3)), (RED, BLUE));
        assert_eq!((c.get(2, 2), c.get(5, 1)), (RED, BLUE));

        // Fit: 4x4 centred in 8x4, background shows on both sides.
        let c = scale_into(&img, Fit::Fit, 8, 4, bg);
        assert_eq!((c.get(0, 0), c.get(1, 3), c.get(6, 0), c.get(7, 3)), (bg, bg, bg, bg));
        assert_eq!((c.get(2, 0), c.get(5, 3)), (RED, BLUE));

        // Center: unscaled, same as Fit here.
        let c = scale_into(&img, Fit::Center, 8, 4, bg);
        assert_eq!((c.get(0, 0), c.get(7, 3)), (bg, bg));
        assert_eq!((c.get(2, 1), c.get(3, 1), c.get(4, 1), c.get(5, 1)), (RED, RED, BLUE, BLUE));

        // Fill: scaled to 8x8 and cropped to the middle rows, covers everything.
        let c = scale_into(&img, Fit::Fill, 8, 4, bg);
        assert_eq!((c.get(0, 0), c.get(0, 3), c.get(7, 0), c.get(7, 3)), (RED, RED, BLUE, BLUE));
        assert!(c.pixels.iter().all(|&p| p != 0x00c800), "no background");

        // Center with an image larger than the target crops it around the middle.
        let c = scale_into(&img, Fit::Center, 2, 2, bg);
        assert_eq!((c.get(0, 0), c.get(1, 1)), (RED, BLUE));

        // Degenerate sizes do not panic.
        assert_eq!(scale_into(&img, Fit::Fill, 0, 0, bg).pixels.len(), 0);
        let empty = Image { width: 0, height: 0, rgba: Vec::new() };
        let c = scale_into(&empty, Fit::Fit, 3, 3, bg);
        assert_eq!(c.get(1, 1), bg);
    }
}

