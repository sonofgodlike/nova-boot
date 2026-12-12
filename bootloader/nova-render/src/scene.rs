//! Draws a whole boot screen: background, menu, title, countdown and hint.

use crate::anim::Pose;
use crate::assets::{draw_image, scale_into, Assets};
use crate::canvas::{Canvas, PxRect};
use crate::layout::{menu_items, rect_px, resolve};
use crate::text::{draw_text, fit_text, measure};
use crate::theme::{Align, Box_, MenuLayout, Rgb, TextEl, Theme};
use alloc::string::{String, ToString};
use serde::{Deserialize, Serialize};

/// One menu entry as shown: its title and icon class (a key of [`Theme::icons`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewEntry {
    pub title: String,
    pub icon: Option<String>,
}

/// What the menu shows this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuView<'a> {
    pub entries: &'a [ViewEntry],
    pub selected: usize,
    /// Seconds left; `None` hides the countdown text.
    pub countdown: Option<u32>,
    /// Where the animations stand; `None` draws the settled, still screen.
    pub pose: Option<&'a Pose>,
    /// Hour and minute, shown where a text holds `{time}`.
    pub clock: Option<(u8, u8)>,
}

/// The parts of a frame that stay the same for one theme and size: the background, scaled and
/// dimmed once, and the menu panel drawn over it once, so each frame only copies them.
pub struct Frame {
    background: Canvas,
    /// The background with the menu panel drawn on it, and where and how the panel was drawn.
    /// Used while the theme being rendered still has that panel in that place; the app keeps a
    /// frame while the menu is moved, and then the panel is drawn every frame instead.
    with_panel: Option<(PxRect, Box_, Canvas)>,
}

fn to_i32(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

fn rect(x: i64, y: i64, w: i64, h: i64) -> PxRect {
    PxRect { x: to_i32(x), y: to_i32(y), w: to_i32(w), h: to_i32(h) }
}

/// `r` shrunk by `p` on every side.
fn inset(r: PxRect, p: u16) -> PxRect {
    let p = p as i64;
    rect(r.x as i64 + p, r.y as i64 + p, r.w as i64 - 2 * p, r.h as i64 - 2 * p)
}

impl Frame {
    /// Scales the background image (or fills the fallback colour when it did not load) to `w` x `h`
    /// and dims it.
    pub fn new(theme: &Theme, assets: &Assets, w: u32, h: u32) -> Frame {
        let bg = &theme.background;
        let mut background = match bg.image.as_deref().and_then(|name| assets.image(name)) {
            Some(img) => scale_into(img, bg.fit, w, h, bg.color),
            None => Canvas::new(w, h, bg.color),
        };
        let all = rect(0, 0, w as i64, h as i64);
        background.fill_rect(all, Rgb(0, 0, 0), bg.dim);
        // The panel is the first thing drawn over the background and does not change with the
        // selection, so drawing it here gives the same pixels as drawing it every frame.
        let with_panel = theme.menu.panel.as_ref().map(|p| {
            let menu = rect_px(&theme.menu.rect, w, h);
            let mut c = background.clone();
            draw_panel(&mut c, menu, p);
            (menu, p.clone(), c)
        });
        Frame { background, with_panel }
    }

    /// Draws the whole screen into `out`, which is resized to the frame's size.
    pub fn render(&self, theme: &Theme, assets: &Assets, view: &MenuView, out: &mut Canvas) {
        let (w, h) = (self.background.width, self.background.height);
        let baked = self.with_panel.as_ref().filter(|(menu, panel, _)| {
            theme.menu.panel.as_ref() == Some(panel) && rect_px(&theme.menu.rect, w, h) == *menu
        });
        out.width = w;
        out.height = h;
        out.pixels.clear();
        out.pixels.extend_from_slice(&baked.map_or(&self.background, |(_, _, c)| c).pixels);
        out.set_clip(None);

        draw_menu(out, theme, assets, view, baked.is_some());
        if let Some(el) = &theme.title {
            draw_element(out, assets, el, &el.text);
        }
        if let (Some(el), Some(secs)) = (&theme.countdown, view.countdown) {
            draw_element(out, assets, el, &el.text.replace("%d", &secs.to_string()));
        }
        if let Some(el) = &theme.hint {
            draw_element(out, assets, el, &el.text);
        }
    }
}

/// The menu panel over the whole menu rect `menu`, clipped to it.
fn draw_panel(out: &mut Canvas, menu: PxRect, p: &Box_) {
    out.set_clip(Some(menu));
    out.fill_round_rect(menu, p.radius, p.color, p.opacity);
    out.set_clip(None);
}

/// Panel (unless `panel_drawn`, as [`Frame::new`] drew it), highlight, icons and titles, all
/// clipped to the menu rect.
fn draw_menu(out: &mut Canvas, theme: &Theme, assets: &Assets, view: &MenuView, panel_drawn: bool) {
    let m = &theme.menu;
    let menu = rect_px(&m.rect, out.width, out.height);
    if let Some(p) = m.panel.as_ref().filter(|_| !panel_drawn) {
        draw_panel(out, menu, p);
    }
    out.set_clip(Some(menu));
    let area = inset(menu, m.panel.as_ref().map_or(0, |p| p.padding));
    let count = view.entries.len();
    let (items, first) = menu_items(m, area, count, view.selected);
    let selected = view.selected.min(count.saturating_sub(1));
    let shown = || items.iter().enumerate().map(|(i, r)| (first + i, *r));

    // menu_items scrolls so the selected item is always among the shown ones.
    if let Some(r) = selected.checked_sub(first).and_then(|i| items.get(i)) {
        out.fill_round_rect(*r, m.highlight.radius, m.highlight.color, m.highlight.opacity);
    }

    let icon_size = if m.show_icons { m.icon_size as i64 } else { 0 };
    let (_, text_h) = measure(assets, &m.font, m.size, "");
    let (text_h, gap) = (text_h as i64, m.size as i64 / 2);
    for (i, r) in shown() {
        let image = view.entries[i]
            .icon
            .as_ref()
            .and_then(|class| theme.icons.get(class))
            .and_then(|file| assets.image(file));
        let Some(image) = image.filter(|_| icon_size > 0) else { continue };
        let c = inset(r, m.highlight.padding);
        let at = match m.layout {
            // Left in the content box, centred vertically in the item.
            MenuLayout::List => rect(c.x as i64, r.y as i64 + (r.h as i64 - icon_size) / 2, icon_size, icon_size),
            // Centred in the content box above the title line.
            MenuLayout::Row | MenuLayout::Grid => rect(
                c.x as i64 + (c.w as i64 - icon_size) / 2,
                c.y as i64 + (c.h as i64 - text_h - icon_size) / 2,
                icon_size,
                icon_size,
            ),
        };
        draw_image(out, image, at);
    }

    for (i, r) in shown() {
        let c = inset(r, m.highlight.padding);
        let colour = if i == selected { m.selected_color } else { m.color };
        let (x, max_w, y) = match m.layout {
            // Right of the icon column (kept for every entry so titles line up), centred vertically.
            MenuLayout::List => {
                let x = c.x as i64 + if icon_size > 0 { icon_size + gap } else { 0 };
                (x, c.x as i64 + c.w as i64 - x, r.y as i64 + (r.h as i64 - text_h) / 2)
            }
            // Along the bottom of the content box, centred horizontally.
            MenuLayout::Row | MenuLayout::Grid => (c.x as i64, c.w as i64, c.y as i64 + c.h as i64 - text_h),
        };
        if max_w <= 0 {
            continue;
        }
        let title = fit_text(assets, &m.font, m.size, &view.entries[i].title, to_i32(max_w));
        let x = match m.layout {
            MenuLayout::List => x,
            MenuLayout::Row | MenuLayout::Grid => x + (max_w - measure(assets, &m.font, m.size, &title).0 as i64) / 2,
        };
        draw_text(out, assets, &m.font, m.size, &title, to_i32(x), to_i32(y), colour);
    }
    out.set_clip(None);
}

/// Draws a title/countdown/hint text: its `y` is the top, its `x` the left edge, centre or right
/// edge as `align` says.
fn draw_element(out: &mut Canvas, assets: &Assets, el: &TextEl, text: &str) {
    let (w, h) = (out.width, out.height);
    let x = resolve(&el.x, w) as i64;
    let y = resolve(&el.y, h);
    let tw = measure(assets, &el.font, el.size, text).0 as i64;
    let left = match el.align {
        Align::Left => x,
        Align::Center => x - tw / 2,
        Align::Right => x - tw,
    };
    draw_text(out, assets, &el.font, el.size, text, to_i32(left), y, el.color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::PxRect;
    use crate::layout::{menu_items, rect_px};
    use crate::theme::{parse_theme, Rgb};
    use alloc::vec::Vec;
    use std::path::PathBuf;

    /// FNV-1a of the 320x180 render of `tests/themes/basic` with [`app_entries`], selected 1, countdown 5.
    const BASIC_320X180_CHECKSUM: u64 = 0x7bfc_af8d_287b_1e64;
    /// The same for [`heavy_theme_checksum`]'s theme at 1280x800, taken before the panel was baked
    /// into the frame and the corner maths changed.
    const HEAVY_1280X800_CHECKSUM: u64 = 0x3b88_f1fa_ef88_38be;

    fn theme_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/themes/basic")
    }

    fn read(name: &str) -> Option<Vec<u8>> {
        std::fs::read(theme_dir().join(name)).ok()
    }

    /// The basic theme with `edit` applied to its JSON.
    fn theme_with(edit: impl FnOnce(&mut serde_json::Value)) -> Theme {
        let mut v: serde_json::Value = serde_json::from_slice(&read("theme.json").unwrap()).unwrap();
        edit(&mut v);
        parse_theme(&v.to_string()).unwrap()
    }

    fn basic() -> (Theme, Assets) {
        let t = theme_with(|_| {});
        let (a, problems) = Assets::load(&t, &read);
        assert_eq!(problems, []);
        (t, a)
    }

    fn entries(list: &[(&str, Option<&str>)]) -> Vec<ViewEntry> {
        list.iter().map(|(t, i)| ViewEntry { title: (*t).into(), icon: i.map(Into::into) }).collect()
    }

    /// The app's default sample entries.
    fn app_entries() -> Vec<ViewEntry> {
        entries(&[
            ("CachyOS", Some("cachyos")),
            ("Windows Boot Manager", Some("windows")),
            ("Firmware settings", Some("firmware")),
            ("Reboot", Some("reboot")),
        ])
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(t: &Theme, a: &Assets, w: u32, h: u32, e: &[ViewEntry], selected: usize, countdown: Option<u32>) -> Canvas {
        let frame = Frame::new(t, a, w, h);
        let mut out = Canvas::new(1, 1, Rgb(0, 0, 0));
        frame.render(t, a, &MenuView { entries: e, selected, countdown, pose: None, clock: None }, &mut out);
        assert_eq!((out.width, out.height, out.pixels.len()), (w, h, w as usize * h as usize));
        out
    }

    fn checksum(c: &Canvas) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for p in &c.pixels {
            for b in p.to_le_bytes() {
                h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }

    fn inside(r: PxRect, x: u32, y: u32) -> bool {
        let (x, y) = (x as i64, y as i64);
        x >= r.x as i64 && y >= r.y as i64 && x < r.x as i64 + r.w as i64 && y < r.y as i64 + r.h as i64
    }

    /// Pixels (x, y) where `a` and `b` differ.
    fn diff(a: &Canvas, b: &Canvas) -> Vec<(u32, u32)> {
        assert_eq!((a.width, a.height), (b.width, b.height));
        (0..a.height).flat_map(|y| (0..a.width).map(move |x| (x, y))).filter(|&(x, y)| a.get(x, y) != b.get(x, y)).collect()
    }

    /// The item rectangles of the basic theme's menu at `w` x `h`, as the renderer places them.
    fn items(t: &Theme, w: u32, h: u32, count: usize, selected: usize) -> Vec<PxRect> {
        let m = rect_px(&t.menu.rect, w, h);
        let p = t.menu.panel.as_ref().map_or(0, |p| p.padding as i32);
        let area = PxRect { x: m.x + p, y: m.y + p, w: m.w - 2 * p, h: m.h - 2 * p };
        menu_items(&t.menu, area, count, selected).0
    }

    #[test]
    fn renders_basic_theme_deterministically() {
        let (t, a) = basic();
        let e = app_entries();
        let one = draw(&t, &a, 320, 180, &e, 1, Some(5));
        let two = draw(&t, &a, 320, 180, &e, 1, Some(5));
        assert!(one.pixels == two.pixels);
        // Something besides the background was drawn.
        let bare = theme_with(|v| {
            v["menu"]["panel"] = serde_json::Value::Null;
            v["title"] = serde_json::Value::Null;
            v["countdown"] = serde_json::Value::Null;
            v["hint"] = serde_json::Value::Null;
        });
        assert!(!diff(&one, &draw(&bare, &a, 320, 180, &[], 0, None)).is_empty());
        let sum = checksum(&one);
        assert_eq!(sum, BASIC_320X180_CHECKSUM, "checksum {sum:#018x}");
    }

    #[test]
    fn background_dims_and_falls_back() {
        let (t, a) = basic();
        let plain = theme_with(|v| {
            v["menu"]["panel"] = serde_json::Value::Null;
            v["title"] = serde_json::Value::Null;
            v["countdown"] = serde_json::Value::Null;
            v["hint"] = serde_json::Value::Null;
            v["background"]["dim"] = 0.into();
        });
        let bg = crate::assets::scale_into(a.image("background.png").unwrap(), t.background.fit, 64, 36, t.background.color);
        assert!(draw(&plain, &a, 64, 36, &[], 0, None).pixels == bg.pixels, "undimmed background is the scaled image");
        let dimmed = theme_with(|v| {
            v["menu"]["panel"] = serde_json::Value::Null;
            v["title"] = serde_json::Value::Null;
            v["countdown"] = serde_json::Value::Null;
            v["hint"] = serde_json::Value::Null;
            v["background"]["dim"] = 50.into();
        });
        let c = draw(&dimmed, &a, 64, 36, &[], 0, None);
        let (Rgb(r0, g0, b0), Rgb(r1, g1, b1)) = (bg.get(10, 10), c.get(10, 10));
        assert!(r1.abs_diff(r0 / 2) <= 1 && g1.abs_diff(g0 / 2) <= 1 && b1.abs_diff(b0 / 2) <= 1, "{:?} -> {:?}", bg.get(10, 10), c.get(10, 10));
        // A background that did not load leaves the fallback colour.
        let (no_bg, _) = Assets::load(&plain, &|n: &str| if n == "background.png" { None } else { read(n) });
        let c = draw(&plain, &no_bg, 64, 36, &[], 0, None);
        assert!(c.pixels.iter().all(|&p| p == 0x101418));
    }

    #[test]
    fn selected_moves_highlight() {
        let (_, a) = basic();
        // A plain background, so both items sit on the same colour.
        let t = theme_with(|v| v["background"]["image"] = serde_json::Value::Null);
        let e = app_entries();
        let r = items(&t, 320, 180, e.len(), 0);
        // A point in each item right of any text, where only the highlight paints.
        let (p0, p1) = ((r[0].x + r[0].w - 8) as u32, (r[1].x + r[1].w - 8) as u32);
        let (y0, y1) = ((r[0].y + r[0].h / 2) as u32, (r[1].y + r[1].h / 2) as u32);
        let s0 = draw(&t, &a, 320, 180, &e, 0, None);
        let s1 = draw(&t, &a, 320, 180, &e, 1, None);
        assert_ne!(s0.get(p0, y0), s0.get(p1, y1), "selected item looks different");
        assert_eq!(s0.get(p0, y0), s1.get(p1, y1));
        assert_eq!(s0.get(p1, y1), s1.get(p0, y0));
        // Text colour follows the selection too: the selected title is drawn in selected_color (black).
        let dark = |c: &Canvas, r: PxRect| (r.y..r.y + r.h).any(|y| (r.x..r.x + r.w).any(|x| c.get(x as u32, y as u32) == Rgb(0, 0, 0)));
        assert!(dark(&s0, r[0]) && !dark(&s0, r[1]));
        assert!(dark(&s1, r[1]) && !dark(&s1, r[0]));
    }

    #[test]
    fn countdown_hidden_when_none() {
        let (t, a) = basic();
        let e = app_entries();
        let none = draw(&t, &a, 320, 180, &e, 0, None);
        let five = draw(&t, &a, 320, 180, &e, 0, Some(5));
        let fifty = draw(&t, &a, 320, 180, &e, 0, Some(50));
        let changed = diff(&none, &five);
        assert!(!changed.is_empty(), "the countdown is drawn");
        // Only around the countdown's line (y = 80% of 180 = 144).
        assert!(changed.iter().all(|&(_, y)| (140..170).contains(&y)), "{:?}", changed.first());
        assert!(!diff(&five, &fifty).is_empty(), "%d is replaced by the seconds");
        let no_countdown = theme_with(|v| v["countdown"] = serde_json::Value::Null);
        assert!(none.pixels == draw(&no_countdown, &a, 320, 180, &e, 0, None).pixels);
        assert!(none.pixels == draw(&no_countdown, &a, 320, 180, &e, 0, Some(5)).pixels);
    }

    #[test]
    fn text_elements_anchor_by_align() {
        let (_, a) = basic();
        let only_title = |align: &str| {
            theme_with(|v| {
                v["menu"]["panel"] = serde_json::Value::Null;
                v["countdown"] = serde_json::Value::Null;
                v["hint"] = serde_json::Value::Null;
                v["background"]["image"] = serde_json::Value::Null;
                v["background"]["dim"] = 0.into();
                v["title"]["align"] = align.into();
                v["title"]["x"] = serde_json::json!({ "pct": 50.0, "px": 0 });
            })
        };
        let bounds = |c: &Canvas| {
            let xs: Vec<u32> = diff(c, &Canvas::new(320, 180, Rgb(0x10, 0x14, 0x18))).iter().map(|p| p.0).collect();
            (*xs.iter().min().unwrap(), *xs.iter().max().unwrap())
        };
        let (l0, l1) = bounds(&draw(&only_title("left"), &a, 320, 180, &[], 0, None));
        let (c0, c1) = bounds(&draw(&only_title("center"), &a, 320, 180, &[], 0, None));
        let (r0, r1) = bounds(&draw(&only_title("right"), &a, 320, 180, &[], 0, None));
        assert!((160..164).contains(&l0), "left starts at x: {l0}");
        assert!((156..=160).contains(&r1), "right ends at x: {r1}");
        assert!(((c0 + c1) / 2).abs_diff(160) <= 2, "centre around x: {c0}..{c1}");
        assert!(l1 > 200 && r0 < 120);
    }

    #[test]
    fn many_entries_stay_in_menu() {
        let (t, a) = basic();
        let many: Vec<ViewEntry> =
            (0..14).map(|i| ViewEntry { title: alloc::format!("Entry number {i} with a fairly long title"), icon: Some("reboot".into()) }).collect();
        for (w, h) in [(320, 180), (1600, 900)] {
            let m = rect_px(&t.menu.rect, w, h);
            let empty = draw(&t, &a, w, h, &[], 0, Some(3));
            for selected in [0, 7, 13, 99] {
                let full = draw(&t, &a, w, h, &many, selected, Some(3));
                let changed = diff(&empty, &full);
                assert!(!changed.is_empty());
                assert!(changed.iter().all(|&(x, y)| inside(m, x, y)), "{w}x{h} selected {selected}: {:?}", changed.iter().find(|&&(x, y)| !inside(m, x, y)));
            }
        }
        // A menu smaller than one item: the item is clipped to the menu rect.
        for layout in ["list", "row"] {
            let tiny = theme_with(|v| {
                v["menu"]["rect"]["h"] = serde_json::json!({ "pct": 0.0, "px": 9 });
                v["menu"]["rect"]["w"] = serde_json::json!({ "pct": 0.0, "px": 30 });
                v["menu"]["layout"] = layout.into();
                v["menu"]["panel"] = serde_json::Value::Null;
                v["menu"]["item_height"] = 60.into();
                v["menu"]["icon_size"] = 50.into();
            });
            let m = rect_px(&tiny.menu.rect, 320, 180);
            let changed = diff(&draw(&tiny, &a, 320, 180, &[], 0, None), &draw(&tiny, &a, 320, 180, &many, 3, None));
            assert!(!changed.is_empty(), "{layout}");
            assert!(changed.iter().all(|&(x, y)| inside(m, x, y)), "{layout}: {:?}", changed.iter().find(|&&(x, y)| !inside(m, x, y)));
        }
    }

    #[test]
    fn long_title_truncated() {
        let (t, a) = basic();
        let short = entries(&[("A", None), ("", None)]);
        let long = entries(&[("A", None), ("An extremely long entry title that cannot possibly fit in the menu", None)]);
        let base = draw(&t, &a, 320, 180, &short, 0, None);
        let c = draw(&t, &a, 320, 180, &long, 0, None);
        let r = items(&t, 320, 180, 2, 0)[1];
        let pad = t.menu.highlight.padding as i32;
        let changed = diff(&base, &c);
        assert!(!changed.is_empty());
        // The text stays inside the item's content box and reaches close to its right edge ("…").
        let content_right = (r.x + r.w - pad) as u32;
        assert!(changed.iter().all(|&(x, y)| inside(r, x, y) && x < content_right), "{:?}", changed.iter().max());
        assert!(changed.iter().any(|&(x, _)| x + 12 >= content_right), "rightmost {:?}", changed.iter().map(|p| p.0).max());
    }

    #[test]
    fn missing_icon_no_panic() {
        let (t, a) = basic();
        let plain = draw(&t, &a, 320, 180, &entries(&[("Firmware settings", None), ("Reboot", None)]), 0, None);
        // An icon class without a file in the theme, or an unknown class, draws no icon.
        for class in ["windows", "beos", ""] {
            let c = draw(&t, &a, 320, 180, &entries(&[("Firmware settings", Some(class)), ("Reboot", None)]), 0, None);
            assert!(c.pixels == plain.pixels, "{class}");
        }
        // An icon file that failed to load draws no icon either.
        let (no_icons, problems) = Assets::load(&t, &|n: &str| if n.ends_with(".png") && n != "background.png" { None } else { read(n) });
        assert_eq!(problems.len(), 2);
        let with = entries(&[("Firmware settings", Some("firmware")), ("Reboot", Some("reboot"))]);
        assert!(draw(&t, &no_icons, 320, 180, &with, 0, None).pixels == plain.pixels);
        // With the files present the icons do show.
        assert!(draw(&t, &a, 320, 180, &with, 0, None).pixels != plain.pixels);
        // show_icons false hides them.
        let hidden = theme_with(|v| v["menu"]["show_icons"] = false.into());
        assert!(draw(&hidden, &a, 320, 180, &with, 0, None).pixels == draw(&hidden, &a, 320, 180, &entries(&[("Firmware settings", None), ("Reboot", None)]), 0, None).pixels);
    }

    #[test]
    fn frame_reuses_background() {
        let (t, a) = basic();
        let e = app_entries();
        let frame = Frame::new(&t, &a, 320, 180);
        // Rendering never looks at the background image again: assets without it give the same frames.
        let (no_bg, _) = Assets::load(&t, &|n: &str| if n == "background.png" { None } else { read(n) });
        let mut out = Canvas::new(0, 0, Rgb(0, 0, 0));
        let mut first = None;
        for i in 0..60 {
            frame.render(&t, &no_bg, &MenuView { entries: &e, selected: i % 4, countdown: Some(5), pose: None, clock: None }, &mut out);
            if i == 0 {
                first = Some(out.pixels.clone());
            }
        }
        frame.render(&t, &no_bg, &MenuView { entries: &e, selected: 0, countdown: Some(5), pose: None, clock: None }, &mut out);
        assert!(Some(&out.pixels) == first.as_ref());
        assert!(out.pixels == draw(&t, &a, 320, 180, &e, 0, Some(5)).pixels);
    }

    /// A frame made for one theme and drawn with another whose menu or panel moved (the app keeps
    /// frames while the menu is dragged) looks exactly like a frame made for the new theme.
    #[test]
    fn frame_follows_menu_and_panel_changes() {
        let (t, a) = basic();
        let e = app_entries();
        let frame = Frame::new(&t, &a, 320, 180);
        let moved = theme_with(|v| v["menu"]["rect"]["x"] = serde_json::json!({ "pct": 10.0, "px": 3 }));
        let rounder = theme_with(|v| v["menu"]["panel"]["radius"] = 40.into());
        let no_panel = theme_with(|v| v["menu"]["panel"] = serde_json::Value::Null);
        let mut out = Canvas::new(0, 0, Rgb(0, 0, 0));
        for other in [&moved, &rounder, &no_panel, &t] {
            frame.render(other, &a, &MenuView { entries: &e, selected: 1, countdown: Some(5), pose: None, clock: None }, &mut out);
            assert!(out.pixels == draw(other, &a, 320, 180, &e, 1, Some(5)).pixels);
        }
    }

    /// A big panel radius and title, as the heavy VM scenario draws them: the frame is the same
    /// whether the panel is drawn once in `Frame::new` or every frame.
    #[test]
    fn heavy_theme_checksum() {
        let (_, a) = basic();
        let heavy = theme_with(|v| {
            v["menu"]["rect"] = serde_json::json!({ "x": {"pct": 10.0, "px": 0}, "y": {"pct": 10.0, "px": 0},
                                                    "w": {"pct": 80.0, "px": 0}, "h": {"pct": 85.0, "px": 0} });
            v["menu"]["panel"]["radius"] = 300.into();
            v["title"]["size"] = 120.into();
        });
        let c = draw(&heavy, &a, 1280, 800, &app_entries(), 1, Some(5));
        let sum = checksum(&c);
        assert_eq!(sum, HEAVY_1280X800_CHECKSUM, "checksum {sum:#018x}");
    }

    #[test]
    fn selected_past_the_end_is_clamped() {
        let (_, a) = basic();
        let many: Vec<ViewEntry> = (0..14).map(|i| ViewEntry { title: alloc::format!("Entry {i}"), icon: Some("reboot".into()) }).collect();
        for layout in ["list", "row"] {
            let t = theme_with(|v| v["menu"]["layout"] = layout.into());
            let m = rect_px(&t.menu.rect, 320, 180);
            let empty = draw(&t, &a, 320, 180, &[], 0, None);
            for e in [&many[..3], &many[..]] {
                let last = draw(&t, &a, 320, 180, e, e.len() - 1, None);
                for selected in [e.len(), 99, usize::MAX] {
                    // Same as selecting the last entry: the window scrolls to the end and highlights it.
                    let c = draw(&t, &a, 320, 180, e, selected, None);
                    assert!(c.pixels == last.pixels, "{layout} {} entries, selected {selected}", e.len());
                    assert!(diff(&empty, &c).iter().all(|&(x, y)| inside(m, x, y)));
                }
            }
        }
    }

    #[test]
    fn degenerate_sizes_no_panic() {
        let (t, a) = basic();
        let e = app_entries();
        for (w, h) in [(0, 0), (0, 50), (50, 0), (1, 1)] {
            draw(&t, &a, w, h, &e, 2, Some(1));
        }
        for layout in ["list", "row"] {
            let odd = theme_with(|v| {
                v["menu"]["layout"] = layout.into();
                v["menu"]["icon_size"] = 0.into();
                v["menu"]["item_height"] = 0.into();
                v["menu"]["spacing"] = 0.into();
            });
            draw(&odd, &a, 320, 180, &e, 1, Some(1));
            for rect in [
                serde_json::json!({ "x": {"pct": 10.0, "px": 0}, "y": {"pct": 10.0, "px": 0}, "w": {"pct": 0.0, "px": 0}, "h": {"pct": 50.0, "px": 0} }),
                serde_json::json!({ "x": {"pct": 10.0, "px": 0}, "y": {"pct": 10.0, "px": 0}, "w": {"pct": 50.0, "px": 0}, "h": {"pct": 0.0, "px": 0} }),
                serde_json::json!({ "x": {"pct": 10.0, "px": 0}, "y": {"pct": 10.0, "px": 0}, "w": {"pct": 0.0, "px": -40}, "h": {"pct": 0.0, "px": -40} }),
                serde_json::json!({ "x": {"pct": 0.0, "px": i32::MAX}, "y": {"pct": 0.0, "px": i32::MIN}, "w": {"pct": 0.0, "px": i32::MAX}, "h": {"pct": 0.0, "px": i32::MAX} }),
            ] {
                let zero = theme_with(|v| {
                    v["menu"]["layout"] = layout.into();
                    v["menu"]["rect"] = rect.clone();
                });
                let c = draw(&zero, &a, 320, 180, &e, 1, None);
                let empty = draw(&zero, &a, 320, 180, &[], 0, None);
                assert!(c.pixels == empty.pixels, "an empty menu draws no items");
            }
            let huge = theme_with(|v| {
                v["menu"]["layout"] = layout.into();
                v["menu"]["icon_size"] = u16::MAX.into();
                v["menu"]["item_height"] = u16::MAX.into();
                v["menu"]["highlight"]["padding"] = u16::MAX.into();
                v["menu"]["panel"]["padding"] = 30.into();
            });
            draw(&huge, &a, 320, 180, &e, 3, Some(u32::MAX));
        }
    }
}
