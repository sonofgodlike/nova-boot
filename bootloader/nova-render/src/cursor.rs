//! The mouse pointer: an arrow, a dot or a ring (or the theme's image), drawn over everything.

use crate::assets::{draw_image, Assets};
use crate::canvas::{Canvas, PxRect};
use crate::theme::{Pointer, PointerStyle, Rgb};
use alloc::vec;
use alloc::vec::Vec;

/// The arrow's outline in a 12 x 20 box, tip at the top left.
const ARROW: [(i64, i64); 7] = [(0, 0), (0, 17), (4, 13), (7, 20), (10, 19), (7, 12), (12, 12)];
const ARROW_W: i64 = 12;
const ARROW_H: i64 = 20;
/// The 1 px edge round the shape.
const OUTLINE: Rgb = Rgb(0, 0, 0);

/// Which pixels of a shape are filled; `w` x `h` cells starting `margin` cells before the shape
/// so the outline fits.
struct Shape {
    w: i64,
    h: i64,
    cells: Vec<bool>,
    /// The cell holding the pointer position.
    hot: (i64, i64),
}

/// Whether the point (`px`, `py`), both in 1/(2 * `size`) of the arrow's box height, is inside
/// the arrow (even-odd rule, exact integer maths).
fn in_arrow(px: i64, py: i64, size: i64) -> bool {
    let k = 2 * size;
    let mut inside = false;
    for i in 0..ARROW.len() {
        let (ax, ay) = (ARROW[i].0 * k, ARROW[i].1 * k);
        let (bx, by) = (ARROW[(i + 1) % ARROW.len()].0 * k, ARROW[(i + 1) % ARROW.len()].1 * k);
        if (ay > py) != (by > py) {
            // x of the edge at height py, compared without dividing.
            let lhs = (px - ax) * (by - ay);
            let rhs = (bx - ax) * (py - ay);
            if (by > ay && lhs < rhs) || (by < ay && lhs > rhs) {
                inside = !inside;
            }
        }
    }
    inside
}

fn shape(style: PointerStyle, size: i64) -> Shape {
    let m = 1;
    let (w, h, hot) = match style {
        PointerStyle::Arrow => ((size * ARROW_W + ARROW_H - 1) / ARROW_H + 1, size, (0, 0)),
        PointerStyle::Dot | PointerStyle::Ring => (size, size, (size / 2, size / 2)),
    };
    let (cw, ch) = (w + 2 * m, h + 2 * m);
    let mut cells = vec![false; (cw * ch) as usize];
    let thick = (size / 8).max(2);
    for j in 0..h {
        for i in 0..w {
            let on = match style {
                // The cell's centre in units of 1/(2 * size) of the arrow's height.
                PointerStyle::Arrow => in_arrow((2 * i + 1) * ARROW_H, (2 * j + 1) * ARROW_H, size),
                PointerStyle::Dot | PointerStyle::Ring => {
                    let (dx, dy) = (2 * i + 1 - size, 2 * j + 1 - size);
                    let d2 = dx * dx + dy * dy;
                    let inner = (size - 2 * thick).max(0);
                    d2 <= size * size && (style == PointerStyle::Dot || d2 >= inner * inner)
                }
            };
            cells[((j + m) * cw + i + m) as usize] = on;
        }
    }
    Shape { w: cw, h: ch, cells, hot: (hot.0 + m, hot.1 + m) }
}

/// Draws the pointer with its hot spot (the arrow's tip, the centre of a dot or ring, the top
/// left of an image) at (`x`, `y`). Any position is fine: what falls outside the canvas is not
/// drawn.
pub fn draw_pointer(out: &mut Canvas, p: &Pointer, assets: &Assets, x: i32, y: i32) {
    let size = p.size.clamp(crate::theme::MIN_POINTER, crate::theme::MAX_POINTER) as i64;
    if let Some(img) = p.image.as_deref().and_then(|name| assets.image(name)).filter(|i| i.width > 0 && i.height > 0) {
        // The longer side is `size` long; the top left is the hot spot.
        let longer = img.width.max(img.height) as i64;
        let (w, h) = ((size * img.width as i64 / longer).max(1), (size * img.height as i64 / longer).max(1));
        let at = PxRect { x, y, w: w as i32, h: h as i32 };
        // draw_image clips to the canvas, but its maths wants a rectangle that fits in i32.
        if (x as i64) < out.width as i64 && (y as i64) < out.height as i64 && x as i64 + w > 0 && y as i64 + h > 0 {
            draw_image(out, img, at);
        }
        return;
    }
    let s = shape(p.style, size);
    let (ox, oy) = (x as i64 - s.hot.0, y as i64 - s.hot.1);
    let on = |i: i64, j: i64| i >= 0 && j >= 0 && i < s.w && j < s.h && s.cells[(j * s.w + i) as usize];
    // Skip the work when the whole shape is off screen.
    if ox >= out.width as i64 || oy >= out.height as i64 || ox + s.w <= 0 || oy + s.h <= 0 {
        return;
    }
    for j in 0..s.h {
        for i in 0..s.w {
            let c = if on(i, j) {
                p.color
            } else if (-1..=1).any(|dj| (-1..=1).any(|di| on(i + di, j + dj))) {
                OUTLINE
            } else {
                continue;
            };
            let (px, py) = (ox + i, oy + j);
            if let (Ok(px), Ok(py)) = (i32::try_from(px), i32::try_from(py)) {
                out.blend(px, py, c, 255);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::parse_theme;
    use alloc::vec::Vec;
    use std::path::PathBuf;

    fn read(name: &str) -> Option<Vec<u8>> {
        std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/themes/basic").join(name)).ok()
    }

    fn assets() -> Assets {
        let t = parse_theme(&String::from_utf8(read("theme.json").unwrap()).unwrap()).unwrap();
        Assets::load(&t, &read).0
    }

    fn pointer(style: PointerStyle, size: u16) -> Pointer {
        Pointer { enabled: true, style, color: Rgb(255, 0, 0), size, image: None }
    }

    fn drawn(p: &Pointer, assets: &Assets, x: i32, y: i32) -> Canvas {
        let mut c = Canvas::new(120, 100, Rgb(0, 0, 255));
        draw_pointer(&mut c, p, assets, x, y);
        c
    }

    fn count(c: &Canvas, colour: Rgb) -> usize {
        (0..c.height).flat_map(|y| (0..c.width).map(move |x| (x, y))).filter(|&(x, y)| c.get(x, y) == colour).count()
    }

    #[test]
    fn each_style_draws_its_own_shape() {
        let a = assets();
        let arrow = drawn(&pointer(PointerStyle::Arrow, 32), &a, 40, 30);
        let dot = drawn(&pointer(PointerStyle::Dot, 32), &a, 40, 30);
        let ring = drawn(&pointer(PointerStyle::Ring, 32), &a, 40, 30);
        assert!(arrow.pixels != dot.pixels && dot.pixels != ring.pixels && arrow.pixels != ring.pixels);
        for (name, c) in [("arrow", &arrow), ("dot", &dot), ("ring", &ring)] {
            assert!(count(c, Rgb(255, 0, 0)) > 30, "{name} has its colour");
            assert!(count(c, OUTLINE) > 20, "{name} has a dark outline");
        }
        // A ring is hollow: fewer filled pixels than the dot, and its middle is untouched.
        assert!(count(&ring, Rgb(255, 0, 0)) < count(&dot, Rgb(255, 0, 0)));
        assert_eq!(ring.get(40, 30), Rgb(0, 0, 255));
        assert_eq!(dot.get(40, 30), Rgb(255, 0, 0), "dot and ring are centred on the position");
    }

    #[test]
    fn arrow_tip_is_at_the_position_and_points_up_left() {
        let a = assets();
        let c = drawn(&pointer(PointerStyle::Arrow, 40), &a, 50, 20);
        assert_eq!(c.get(51, 22), Rgb(255, 0, 0), "just inside the tip");
        assert_eq!(c.get(49, 25), OUTLINE, "outline left of the edge");
        assert_eq!(c.get(45, 15), Rgb(0, 0, 255), "nothing up and left of it");
        assert_eq!(c.get(70, 25), Rgb(0, 0, 255), "nothing far to the right of the tip");
        // Bigger size: bigger arrow.
        let big = drawn(&pointer(PointerStyle::Arrow, 80), &a, 10, 10);
        let small = drawn(&pointer(PointerStyle::Arrow, 20), &a, 10, 10);
        assert!(count(&big, Rgb(255, 0, 0)) > 4 * count(&small, Rgb(255, 0, 0)) / 2);
    }

    #[test]
    fn colour_is_used() {
        let a = assets();
        let mut p = pointer(PointerStyle::Dot, 16);
        p.color = Rgb(10, 200, 30);
        let c = drawn(&p, &a, 60, 50);
        assert_eq!(c.get(60, 50), Rgb(10, 200, 30));
    }

    #[test]
    fn stays_in_bounds_at_the_edges() {
        let a = assets();
        for style in [PointerStyle::Arrow, PointerStyle::Dot, PointerStyle::Ring] {
            for size in [8, 24, 96] {
                for (x, y) in [(0, 0), (119, 99), (-5, -5), (-1000, 50), (500, 50), (60, 5000), (i32::MIN, i32::MIN), (i32::MAX, i32::MAX), (-96, 20), (118, 99)] {
                    let c = drawn(&pointer(style, size), &a, x, y);
                    assert_eq!(c.pixels.len(), 120 * 100);
                }
            }
        }
        // Partly off the left edge still shows the visible part.
        let c = drawn(&pointer(PointerStyle::Dot, 32), &a, 0, 50);
        assert_eq!(c.get(0, 50), Rgb(255, 0, 0));
        // Fully off screen changes nothing.
        let c = drawn(&pointer(PointerStyle::Dot, 32), &a, -200, 50);
        assert_eq!(count(&c, Rgb(0, 0, 255)), 120 * 100);
    }

    #[test]
    fn oversized_or_tiny_size_is_clamped() {
        let a = assets();
        let _ = drawn(&pointer(PointerStyle::Ring, 0), &a, 10, 10);
        let _ = drawn(&pointer(PointerStyle::Arrow, u16::MAX), &a, 10, 10);
    }

    #[test]
    fn image_replaces_the_style_when_it_loads() {
        let mut t = parse_theme(&String::from_utf8(read("theme.json").unwrap()).unwrap()).unwrap();
        t.pointer = Pointer { enabled: true, style: PointerStyle::Dot, color: Rgb(255, 0, 0), size: 24, image: Some("reboot.png".into()) };
        let (a, problems) = Assets::load(&t, &read);
        assert_eq!(problems, []);
        let with = drawn(&t.pointer, &a, 20, 20);
        let style_only = drawn(&Pointer { image: None, ..t.pointer.clone() }, &a, 20, 20);
        assert!(with.pixels != style_only.pixels);
        assert_eq!(count(&with, OUTLINE), 0, "an image has no outline of ours");
        // A missing pointer image is reported against pointer.image, like a missing icon.
        t.pointer.image = Some("nope.png".into());
        let problems = Assets::load(&t, &read).1;
        assert_eq!(problems.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), ["pointer.image"]);
        t.pointer.image = Some("reboot.png".into());
        // An image that did not load falls back to the style.
        let missing = drawn(&Pointer { image: Some("nope.png".into()), ..t.pointer.clone() }, &a, 20, 20);
        assert!(missing.pixels == style_only.pixels);
        // Off screen: no panic.
        let _ = drawn(&t.pointer, &a, -100, -100);
        let _ = drawn(&t.pointer, &a, i32::MAX, i32::MAX);
    }
}
