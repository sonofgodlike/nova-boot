//! Anti-aliased single-line text with the theme's fonts.

use crate::assets::Assets;
use crate::canvas::{Canvas, PxRect};
use crate::theme::Rgb;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Glyphs larger than this many ems (plus 2 px) are not rasterised: a damaged font could otherwise
/// ask for a gigabyte-sized bitmap. They are drawn as an outlined box clamped to that size.
pub(crate) const MAX_GLYPH_EM: usize = 4;

/// A font at a pixel size, with its line metrics rounded to whole pixels.
struct Face<'a> {
    font: &'a fontdue::Font,
    px: f32,
    ascent: i32,
    descent: i32,
}

/// One character placed on the line: its glyph, its origin's x offset from the start, and whether
/// it stands in for a character the font lacks (then `glyph` is the "0" whose box is drawn).
struct Placed {
    glyph: u16,
    x: i32,
    missing: bool,
}

/// Rounds half away from zero (`f32::round` needs std); saturates outside `i32`.
fn round(v: f32) -> i32 {
    if v >= 0.0 {
        (v + 0.5) as i32
    } else {
        (v - 0.5) as i32
    }
}

/// The largest glyph box drawn at `size`, in pixels; see [`MAX_GLYPH_EM`].
fn glyph_limit(size: u16) -> i64 {
    (MAX_GLYPH_EM * size as usize + 2) as i64
}

fn face<'a>(assets: &'a Assets, family: &str, size: u16) -> Option<Face<'a>> {
    let font = assets.font(family)?;
    let px = size as f32;
    let (ascent, descent) = match font.horizontal_line_metrics(px) {
        Some(m) => (m.ascent, -m.descent),
        None => (px * 0.8, px * 0.2),
    };
    let limit = glyph_limit(size) as i32;
    Some(Face { font, px, ascent: round(ascent).clamp(-limit, limit), descent: round(descent).clamp(-limit, limit) })
}

#[cfg(test)]
std::thread_local! {
    /// Glyphs placed by this thread, to check that fitting text stays linear.
    static GLYPHS_PLACED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// Glyphs rasterised by this thread, to check that the glyph cache is used.
    static GLYPHS_RASTERISED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Where the next glyph goes: the pen's x and the previous glyph (for kerning; `None` after a
/// missing character).
#[derive(Clone, Copy)]
struct Pen {
    x: f32,
    prev: Option<u16>,
}

const PEN_START: Pen = Pen { x: 0.0, prev: None };

impl Face<'_> {
    /// Places `ch` (not a control character) at the pen and moves the pen past it.
    fn place(&self, pen: &mut Pen, ch: char) -> Placed {
        let limit = glyph_limit(self.px as u16) as f32;
        let idx = self.font.lookup_glyph_index(ch);
        let missing = idx == 0;
        let glyph = if missing { self.font.lookup_glyph_index('0') } else { idx };
        if let (Some(p), false) = (pen.prev, missing) {
            let kern = self.font.horizontal_kern_indexed(p, glyph, self.px).unwrap_or(0.0);
            pen.x += kern.clamp(-limit, limit);
        }
        #[cfg(test)]
        GLYPHS_PLACED.with(|n| n.set(n.get() + 1));
        let placed = Placed { glyph, x: round(pen.x), missing };
        pen.x += self.font.metrics_indexed(glyph, self.px).advance_width.clamp(0.0, limit);
        pen.prev = (!missing).then_some(glyph);
        placed
    }

    /// Lays `text` out on one line; returns the glyphs and the total advance. Control characters
    /// are skipped. `measure`, `draw_text` and `fit_text` all place glyphs the same way so they agree.
    fn layout(&self, text: &str) -> (Vec<Placed>, i32) {
        let mut pen = PEN_START;
        let out = text.chars().filter(|c| !c.is_control()).map(|ch| self.place(&mut pen, ch)).collect();
        (out, round(pen.x))
    }
}

/// Width and height of `text` in pixels: the width it advances, the height ascent + descent.
/// `(0, 0)` when the font is not loaded.
pub fn measure(assets: &Assets, family: &str, size: u16, text: &str) -> (i32, i32) {
    match face(assets, family, size) {
        Some(f) => (f.layout(text).1, f.ascent + f.descent),
        None => (0, 0),
    }
}

/// Draws `text` with its top-left at `(x, y)` (baseline at `y + ascent`) and returns the width it
/// advanced. Characters the font lacks are drawn as an outlined box the size of its "0". Nothing is
/// drawn when the font is not loaded.
#[allow(clippy::too_many_arguments)] // the signature the renderer and app share
pub fn draw_text(c: &mut Canvas, assets: &Assets, family: &str, size: u16, text: &str, x: i32, y: i32, color: Rgb) -> i32 {
    draw_text_alpha(c, assets, family, size, text, x, y, color, 255)
}

/// [`draw_text`] faded: `alpha` 0-255 scales every glyph pixel's coverage (255 draws exactly as
/// `draw_text`). Still measures and returns the width when fully transparent.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_alpha(c: &mut Canvas, assets: &Assets, family: &str, size: u16, text: &str, x: i32, y: i32, color: Rgb, alpha: u8) -> i32 {
    let Some(laid) = lay_out(assets, family, size, text) else { return 0 };
    draw_laid(c, assets, &laid, x, y, color, alpha);
    laid.width
}

/// One glyph of [`Laid`] text: its box relative to the text's top left.
#[derive(Debug, Clone, Copy)]
struct Stamp {
    glyph: u16,
    dx: i64,
    dy: i64,
    w: i64,
    h: i64,
    /// Drawn as an outline box: missing from the font, or larger than the limit.
    boxed: bool,
}

/// Text laid out once (the font's float maths, done in software on UEFI) to be drawn any number
/// of times, anywhere, with [`draw_laid`]: exactly as [`draw_text_alpha`] draws it.
pub struct Laid {
    family: String,
    size: u16,
    px: f32,
    stamps: Vec<Stamp>,
    /// What [`draw_text`] returns.
    pub width: i32,
}

/// `text` laid out in `family` at `size`; `None` when the font is not loaded.
pub fn lay_out(assets: &Assets, family: &str, size: u16, text: &str) -> Option<Laid> {
    let f = face(assets, family, size)?;
    let (glyphs, width) = f.layout(text);
    let limit = glyph_limit(size);
    let stamps = glyphs
        .iter()
        .map(|g| {
            let m = f.font.metrics_indexed(g.glyph, f.px);
            let (w, h) = (m.width as i64, m.height as i64);
            let oversized = w > limit || h > limit;
            // An oversized glyph's box sits on the baseline at the pen position, clamped to the limit.
            let (dx, dy, w, h) = if oversized {
                let (w, h) = (w.min(limit), h.min(limit));
                (g.x as i64, f.ascent as i64 - h, w, h)
            } else {
                (g.x as i64 + m.xmin as i64, f.ascent as i64 - m.ymin as i64 - h, w, h)
            };
            Stamp { glyph: g.glyph, dx, dy, w, h, boxed: g.missing || oversized }
        })
        .collect();
    Some(Laid { family: family.into(), size, px: f.px, stamps, width })
}

/// Draws `laid` with its top left at `(x, y)`, every glyph pixel's coverage scaled by `alpha`.
pub fn draw_laid(c: &mut Canvas, assets: &Assets, laid: &Laid, x: i32, y: i32, color: Rgb, alpha: u8) {
    if alpha == 0 {
        return;
    }
    let fade = |a: u8| if alpha == 255 { a } else { ((a as u32 * alpha as u32 + 127) / 255) as u8 };
    for s in &laid.stamps {
        let (left, top, w, h) = (x as i64 + s.dx, y as i64 + s.dy, s.w, s.h);
        if left + w <= 0 || top + h <= 0 || left >= c.width as i64 || top >= c.height as i64 {
            continue;
        }
        if s.boxed {
            outline(c, left, top, w, h, (laid.size as i64 / 16).max(1), color, alpha);
            continue;
        }
        let raster = || {
            #[cfg(test)]
            GLYPHS_RASTERISED.with(|n| n.set(n.get() + 1));
            match assets.font(&laid.family) {
                Some(font) => {
                    let (m, coverage) = font.rasterize_indexed(s.glyph, laid.px);
                    (m.width, coverage)
                }
                None => (0, Vec::new()),
            }
        };
        assets.with_glyph(&laid.family, laid.size, s.glyph, raster, |width, coverage| c.blend_coverage(left, top, width, coverage, color, fade));
    }
}

fn to_i32(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// A `t`-pixel outline of the `w` x `h` box at `(left, top)`; all in i64 so nothing overflows.
#[allow(clippy::too_many_arguments)]
fn outline(c: &mut Canvas, left: i64, top: i64, w: i64, h: i64, t: i64, color: Rgb, alpha: u8) {
    let rect = |x: i64, y: i64, w: i64, h: i64| PxRect { x: to_i32(x), y: to_i32(y), w: to_i32(w), h: to_i32(h) };
    for r in [
        rect(left, top, w, t),
        rect(left, top + h - t, w, t),
        // The sides between the top and bottom bars, so no pixel is blended twice when faded.
        rect(left, top + t, t, h - 2 * t),
        rect(left + w - t, top + t, t, h - 2 * t),
    ] {
        c.fill_rect_alpha(r, color, alpha);
    }
}

/// `text`, or as much of it as fits in `max_w` pixels followed by "…" (just "…", or nothing, when
/// little or no room). Cut text has its trailing whitespace removed before the "…".
///
/// Linear in the length of `text`: one walk keeps the pen at the end of each trimmed prefix, so each
/// candidate's width is that pen plus the "…" glyph. The result is the longest prefix that fits,
/// exactly as if every candidate were measured on its own.
pub fn fit_text(assets: &Assets, family: &str, size: u16, text: &str, max_w: i32) -> String {
    let Some(f) = face(assets, family, size) else {
        // Without its font text measures 0 wide.
        return if max_w >= 0 { text.to_string() } else { String::new() };
    };
    if f.layout(text).1 <= max_w {
        return text.to_string();
    }
    let mut pen = PEN_START;
    // End of `text[..i].trim_end()` and the pen there.
    let mut solid = (0, PEN_START);
    let mut best = None;
    for (i, ch) in text.char_indices() {
        // The candidate cut before `ch`: `text[..i].trim_end()` + "…".
        let mut with_ellipsis = solid.1;
        f.place(&mut with_ellipsis, '…');
        if round(with_ellipsis.x) <= max_w {
            best = Some(solid.0);
        }
        if !ch.is_control() {
            f.place(&mut pen, ch);
        }
        if !ch.is_whitespace() {
            solid = (i + ch.len_utf8(), pen);
        }
    }
    best.map_or_else(String::new, |end| format!("{}…", &text[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::parse_theme;

    const BLACK: Rgb = Rgb(0, 0, 0);
    const WHITE: Rgb = Rgb(255, 255, 255);
    static DEJAVU: &[u8] = include_bytes!("../tests/fixtures/DejaVuSans.ttf");

    fn assets() -> Assets {
        let (a, problems) = load_font(DEJAVU.to_vec());
        assert_eq!(problems, []);
        a
    }

    /// Assets with `font` as family "Main".
    fn load_font(font: Vec<u8>) -> (Assets, Vec<crate::theme::Problem>) {
        let theme = parse_theme(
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
            "title": null, "countdown": null
        }"##,
        )
        .unwrap();
        Assets::load(&theme, &|name: &str| (name == "DejaVuSans.ttf").then(|| font.clone()))
    }

    /// DejaVu with `head.unitsPerEm` set to `upem`, found through the table directory.
    fn with_units_per_em(upem: u16) -> Vec<u8> {
        let mut f = DEJAVU.to_vec();
        let tables = u16::from_be_bytes([f[4], f[5]]) as usize;
        let head = (0..tables).map(|i| 12 + 16 * i).find(|&r| &f[r..r + 4] == b"head").expect("head table");
        let offset = u32::from_be_bytes(f[head + 8..head + 12].try_into().unwrap()) as usize;
        f[offset + 18..offset + 20].copy_from_slice(&upem.to_be_bytes());
        f
    }

    #[test]
    fn damaged_font_glyphs_are_bounded() {
        // unitsPerEm 16 is legal but makes every glyph ~64x too big: "0" at 200 px would be ~13000x19000.
        let (a, problems) = load_font(with_units_per_em(16));
        assert!(a.has_font("Main"), "the font stays loaded");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].path, "fonts[0].file");
        assert!(problems[0].message.contains("damaged"), "{}", problems[0].message);
        let limit = (MAX_GLYPH_EM * 200 + 2) as u32;
        let mut c = Canvas::new(1920, 1080, BLACK);
        draw_text(&mut c, &a, "Main", 200, "0", 0, 0, WHITE);
        let (x0, y0, x1, y1) = painted(&c).expect("an outlined box is drawn");
        assert!(x1 - x0 <= limit && y1 - y0 <= limit, "{:?} limit {limit}", (x0, y0, x1, y1));
        let (_, h) = measure(&a, "Main", 200, "0");
        assert!(h as u32 <= 2 * limit, "height {h}");
        // Extreme positions do not overflow.
        for (x, y) in [(i32::MAX, i32::MAX), (i32::MIN, i32::MIN), (i32::MAX - 900, 0), (0, i32::MAX - 900)] {
            draw_text(&mut c, &a, "Main", 200, "0\u{E000}0", x, y, WHITE);
            draw_text(&mut c, &assets(), "Main", 200, "0\u{E000}0", x, y, WHITE);
        }
    }

    /// Bounding box `(x0, y0, x1, y1)` (exclusive) of the pixels that are not black, if any.
    fn painted(c: &Canvas) -> Option<(u32, u32, u32, u32)> {
        let mut b: Option<(u32, u32, u32, u32)> = None;
        for y in 0..c.height {
            for x in 0..c.width {
                if c.get(x, y) != BLACK {
                    b = Some(match b {
                        None => (x, y, x + 1, y + 1),
                        Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)),
                    });
                }
            }
        }
        b
    }

    /// Each glyph is rasterised once per font and size: later frames reuse it (floats are done in
    /// software on UEFI, and a big title took most of the frame), with the same pixels.
    #[test]
    fn glyphs_rasterised_once() {
        let a = assets();
        let rasterised = || GLYPHS_RASTERISED.with(|n| n.get());
        let mut first = Canvas::new(400, 100, BLACK);
        let before = rasterised();
        draw_text(&mut first, &a, "Main", 60, "Boot ooo", 5, 5, WHITE);
        // B, o, t and the space; "o" three more times from the cache.
        assert_eq!(rasterised() - before, 4);
        let mut again = Canvas::new(400, 100, BLACK);
        draw_text(&mut again, &a, "Main", 60, "Boot ooo", 5, 5, WHITE);
        assert_eq!(rasterised() - before, 4, "all from the cache");
        assert!(first.pixels == again.pixels);
        // Another colour reuses the glyphs; another size does not.
        draw_text(&mut again, &a, "Main", 60, "Boot", 5, 5, Rgb(1, 2, 3));
        assert_eq!(rasterised() - before, 4);
        draw_text(&mut again, &a, "Main", 61, "B", 5, 5, WHITE);
        assert_eq!(rasterised() - before, 5);
        // The same pixels as rasterising every time (a fresh, empty cache).
        let mut fresh = Canvas::new(400, 100, BLACK);
        draw_text(&mut fresh, &assets(), "Main", 60, "Boot ooo", 5, 5, WHITE);
        assert!(first.pixels == fresh.pixels);
    }

    #[test]
    fn measure_monotonic() {
        let a = assets();
        let (w1, h1) = measure(&a, "Main", 24, "W");
        let (w2, h2) = measure(&a, "Main", 24, "WW");
        assert!(w1 > 0 && w2 > w1, "{w1} {w2}");
        assert_eq!(h1, h2);
        assert!((20..=32).contains(&h1), "height {h1} for size 24");
        let (w, h) = measure(&a, "Main", 48, "W");
        assert!(w > w1 && h > h1);
        assert_eq!(measure(&a, "Main", 24, "").0, 0);
        assert_eq!(measure(&a, "Missing", 24, "W"), (0, 0));
    }

    #[test]
    fn draw_text_paints_inside_box_only() {
        let a = assets();
        let text = "Boot menu 123";
        let (w, h) = measure(&a, "Main", 24, text);
        let mut c = Canvas::new(300, 80, BLACK);
        let adv = draw_text(&mut c, &a, "Main", 24, text, 20, 30, WHITE);
        assert_eq!(adv, w);
        let (x0, y0, x1, y1) = painted(&c).expect("text drew something");
        assert!(x0 >= 20 && y0 >= 30 && x1 <= (20 + w) as u32 && y1 <= (30 + h) as u32, "{:?} vs box {w}x{h} at 20,30", (x0, y0, x1, y1));
        // Most of the box is used: the glyphs reach near its left, right and top.
        assert!(x0 <= 24 && x1 + 6 >= (20 + w) as u32 && y0 <= 30 + h as u32 / 3, "{:?}", (x0, y0, x1, y1));
        // Anti-aliased: some pixels are partly covered.
        assert!(c.pixels.iter().any(|&p| p != 0 && p != 0xffffff));
        // Missing font draws nothing; text off the canvas does not panic.
        let mut c = Canvas::new(50, 50, BLACK);
        assert_eq!(draw_text(&mut c, &a, "Missing", 24, text, 0, 0, WHITE), 0);
        assert_eq!(painted(&c), None);
        draw_text(&mut c, &a, "Main", 24, text, -100, -10, WHITE);
        draw_text(&mut c, &a, "Main", 24, text, i32::MAX - 5, i32::MAX - 5, WHITE);
        draw_text(&mut c, &a, "Main", 200, text, i32::MIN, i32::MIN, WHITE);
    }

    #[test]
    fn faded_text() {
        let a = assets();
        // "\u{e000}" has no glyph: its box is faded too.
        let text = "Fade \u{e000}";
        let mut full = Canvas::new(200, 50, BLACK);
        let mut same = Canvas::new(200, 50, BLACK);
        let w = draw_text(&mut full, &a, "Main", 24, text, 5, 5, WHITE);
        assert_eq!(draw_text_alpha(&mut same, &a, "Main", 24, text, 5, 5, WHITE, 255), w);
        assert!(full.pixels == same.pixels, "alpha 255 is draw_text");
        let mut none = Canvas::new(200, 50, BLACK);
        assert_eq!(draw_text_alpha(&mut none, &a, "Main", 24, text, 5, 5, WHITE, 0), w);
        assert_eq!(painted(&none), None);
        let mut half = Canvas::new(200, 50, BLACK);
        draw_text_alpha(&mut half, &a, "Main", 24, text, 5, 5, WHITE, 128);
        let max = |c: &Canvas| c.pixels.iter().map(|&p| p & 0xff).max().unwrap();
        assert_eq!(max(&full), 255);
        assert!((126..=130).contains(&max(&half)), "{}", max(&half));
        assert!(full.pixels.iter().zip(&half.pixels).all(|(&f, &h)| (f & 0xff) >= (h & 0xff)));
    }

    #[test]
    fn missing_glyph_draws_box() {
        let a = assets();
        let (zw, zh) = measure(&a, "Main", 32, "0");
        let pua = "\u{E000}";
        assert_eq!(measure(&a, "Main", 32, pua).0, zw, "advances like a \"0\"");
        let mut c = Canvas::new(80, 60, BLACK);
        let adv = draw_text(&mut c, &a, "Main", 32, pua, 10, 10, WHITE);
        assert_eq!(adv, zw);
        let (x0, y0, x1, y1) = painted(&c).expect("missing glyph draws a box");
        assert!(x0 >= 10 && y0 >= 10 && x1 <= (10 + zw) as u32 && y1 <= (10 + zh) as u32);
        // An outline: the box's edges are painted, its middle is not.
        assert!(x1 - x0 >= 8 && y1 - y0 >= 12, "{:?}", (x0, y0, x1, y1));
        assert_eq!(c.get(x0, (y0 + y1) / 2), WHITE);
        assert_eq!(c.get(x1 - 1, (y0 + y1) / 2), WHITE);
        assert_eq!(c.get((x0 + x1) / 2, y0), WHITE);
        assert_eq!(c.get((x0 + x1) / 2, y1 - 1), WHITE);
        assert_eq!(c.get((x0 + x1) / 2, (y0 + y1) / 2), BLACK);
    }

    /// The original quadratic `fit_text`: the reference the fast one must match exactly.
    fn slow_fit_text(assets: &Assets, family: &str, size: u16, text: &str, max_w: i32) -> String {
        if measure(assets, family, size, text).0 <= max_w {
            return text.to_string();
        }
        for end in text.char_indices().map(|(i, _)| i).rev() {
            let candidate = format!("{}…", text[..end].trim_end());
            if measure(assets, family, size, &candidate).0 <= max_w {
                return candidate;
            }
        }
        String::new()
    }

    #[test]
    fn fit_text_matches_slow_reference() {
        let a = assets();
        let texts = [
            "A very long entry title",
            "AVAVAV To Ty Yo WAVE LTA",
            "Trailing spaces     and more   ",
            "tabs\tand\nnew\u{1}lines here",
            "Missing \u{E000}\u{E001} glyphs \u{E002}",
            "ÄÖÜ ñ ß — “quotes” … already",
            "   ",
            "",
            "x",
        ];
        for text in texts {
            for size in [8, 16, 33] {
                for max_w in [-5, 0, 1, 5, 10, 17, 30, 45, 60, 90, 140, 400] {
                    assert_eq!(fit_text(&a, "Main", size, text, max_w), slow_fit_text(&a, "Main", size, text, max_w), "{text:?} size {size} max_w {max_w}");
                }
            }
            assert_eq!(fit_text(&a, "Missing", 16, text, 10), slow_fit_text(&a, "Missing", 16, text, 10));
            assert_eq!(fit_text(&a, "Missing", 16, text, -1), slow_fit_text(&a, "Missing", 16, text, -1));
        }
    }

    #[test]
    fn fit_text_is_linear() {
        let a = assets();
        // Glyphs placed while fitting `text` into 300 px, and the result.
        let fit = |text: &str| {
            GLYPHS_PLACED.with(|n| n.set(0));
            let fitted = fit_text(&a, "Main", 16, text, 300);
            (GLYPHS_PLACED.with(|n| n.get()), fitted)
        };
        let text: String = "Entry title with words ".chars().cycle().take(3000).collect();
        let (n, _) = fit(&text);
        assert!(n <= 4 * 3000, "{n} glyphs placed for 3000 characters");
        // A 100k-character title gives what its first 2000 characters give, without quadratic work.
        let huge: String = "Entry title with words ".chars().cycle().take(100_000).collect();
        let (n, fitted) = fit(&huge);
        assert!(n <= 4 * 100_000, "{n} glyphs placed for 100k characters");
        assert_eq!(fitted, fit_text(&a, "Main", 16, &huge[..2000], 300));
        assert!(fitted.ends_with('…') && measure(&a, "Main", 16, &fitted).0 <= 300);
    }

    #[test]
    fn fit_text_truncates() {
        let a = assets();
        let long = "A very long entry title";
        let fitted = fit_text(&a, "Main", 16, long, 60);
        assert!(fitted.ends_with('…'), "{fitted}");
        assert!(fitted.len() > "…".len(), "keeps some of the text: {fitted}");
        assert!(long.starts_with(fitted.trim_end_matches('…').trim_end()));
        assert!(measure(&a, "Main", 16, &fitted).0 <= 60);
        // Short text is untouched; nothing fits in no room.
        assert_eq!(fit_text(&a, "Main", 16, "Arch", 200), "Arch");
        assert_eq!(fit_text(&a, "Main", 16, long, 0), "");
        let ell = measure(&a, "Main", 16, "…").0;
        assert_eq!(fit_text(&a, "Main", 16, long, ell), "…");
    }
}
