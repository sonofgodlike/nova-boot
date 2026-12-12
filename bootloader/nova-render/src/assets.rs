//! Theme assets: fonts by family and decoded images by file name, plus image scaling and drawing.

use crate::canvas::{Canvas, PxRect};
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
    /// Glyphs already rasterised, so each frame does not rasterise them again.
    glyphs: RefCell<GlyphCache>,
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
        let mut assets = Assets { fonts: BTreeMap::new(), images: BTreeMap::new(), glyphs: RefCell::default() };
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
        // Names that failed already have a problem; an image used twice is loaded (and reported) once.
        let mut failed: Vec<&String> = Vec::new();
        for (path, name) in images.chain(icons) {
            if assets.images.contains_key(name.as_str()) || failed.contains(&name) {
                continue;
            }
            let result = match read(name) {
                Err(Unread::Missing) => Err(format!("image file \"{name}\" not found")),
                Err(Unread::TooBig(n)) => Err(format!("cannot load image \"{name}\": {}", too_big("file", n, MAX_IMAGE_BYTES))),
                Ok(bytes) => decode_image(&bytes).map_err(|e| format!("cannot load image \"{name}\": {e}")),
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
    /// image and show the fallback colour.
    pub fn release_background(&mut self, theme: &Theme) {
        if let Some(name) = &theme.background.image {
            if !theme.icons.values().any(|icon| icon == name) {
                self.images.remove(name);
            }
        }
    }

    pub fn has_font(&self, family: &str) -> bool {
        self.fonts.contains_key(family)
    }

    pub fn image(&self, name: &str) -> Option<&Image> {
        self.images.get(name)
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
    let (iw, ih, cw, ch) = (img.width as i64, img.height as i64, w as i64, h as i64);
    if iw == 0 || ih == 0 {
        return c;
    }
    // Size of the drawn image; `wider` when its aspect ratio is wider than the canvas's.
    let wider = iw * ch > ih * cw;
    let (dw, dh) = match fit {
        Fit::Stretch => (cw, ch),
        Fit::Center => (iw, ih),
        // Fit matches the canvas on the image's long side, Fill on its short side.
        Fit::Fit | Fit::Fill if wider == (fit == Fit::Fit) => (cw, (ih * cw + iw / 2) / iw),
        Fit::Fit | Fit::Fill => ((iw * ch + ih / 2) / ih, ch),
    };
    let at = PxRect { x: ((cw - dw) / 2) as i32, y: ((ch - dh) / 2) as i32, w: dw as i32, h: dh as i32 };
    draw_image(&mut c, img, at);
    c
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

    /// A PNG with an uncompressed (stored) zlib stream; `rows` are the raw scanlines without filter bytes.
    fn make_png(w: u32, h: u32, colour_type: u8, depth: u8, extra: &[(&[u8; 4], Vec<u8>)], rows: &[Vec<u8>]) -> Vec<u8> {
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let crc = crc32(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        }
        let raw: Vec<u8> = rows.iter().flat_map(|r| std::iter::once(0).chain(r.iter().copied())).collect();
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
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[depth, colour_type, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        for (kind, data) in extra {
            chunk(&mut out, kind, data);
        }
        chunk(&mut out, b"IDAT", &z);
        chunk(&mut out, b"IEND", &[]);
        out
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

impl Assets {
    /// The frames of `name` when it is an animated image.
    pub fn clip(&self, name: &str) -> Option<&crate::clip::Clip> {
        let _ = name;
        None
    }
}
