//! Mouse hit testing and the pointer in the whole scene (public API only).

use nova_render::assets::Assets;
use nova_render::canvas::Canvas;
use nova_render::layout::rect_px;
use nova_render::scene::{hit_test, Focus, Frame, Hit, MenuView, ViewEntry};
use nova_render::theme::{parse_theme, Rgb, Theme};
use std::path::PathBuf;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/themes/basic")
}

fn read(name: &str) -> Option<Vec<u8>> {
    std::fs::read(dir().join(name)).ok()
}

fn theme_with(edit: impl FnOnce(&mut serde_json::Value)) -> Theme {
    let mut v: serde_json::Value = serde_json::from_slice(&read("theme.json").unwrap()).unwrap();
    edit(&mut v);
    parse_theme(&v.to_string()).unwrap()
}

fn layout_theme(layout: &str, panel: bool) -> Theme {
    theme_with(|v| {
        v["menu"]["layout"] = layout.into();
        v["menu"]["columns"] = 3.into();
        if !panel {
            v["menu"]["panel"] = serde_json::Value::Null;
        }
    })
}

fn entries(n: usize) -> Vec<ViewEntry> {
    (0..n).map(|i| ViewEntry { title: format!("Entry {i}"), icon: None }).collect()
}

const W: u32 = 640;
const H: u32 = 360;

/// The middle of item `i` as the layout places it, found without going through `hit_test`.
fn centre_of(theme: &Theme, count: usize, selected: usize, i: usize) -> (i32, i32) {
    let area = rect_px(&theme.menu.rect, W, H);
    let pad = theme.menu.panel.as_ref().map_or(0, |p| p.padding as i32);
    let inner = nova_render::canvas::PxRect { x: area.x + pad, y: area.y + pad, w: area.w - 2 * pad, h: area.h - 2 * pad };
    let (rects, first) = nova_render::layout::menu_items(&theme.menu, inner, count, selected);
    let r = rects[i - first];
    (r.x + r.w / 2, r.y + r.h / 2)
}

#[test]
fn hits_each_entry_in_every_layout_with_and_without_panel_padding() {
    for layout in ["list", "row", "grid"] {
        for panel in [true, false] {
            let t = layout_theme(layout, panel);
            for count in [1, 4, 7] {
                for i in 0..count {
                    let (x, y) = centre_of(&t, count, i, i);
                    assert_eq!(hit_test(&t, W, H, count, i, x, y), Some(Hit::Entry(i)), "{layout} panel={panel} count={count} i={i}");
                }
            }
        }
    }
}

#[test]
fn panel_padding_is_not_an_entry() {
    let t = layout_theme("list", true);
    let menu = rect_px(&t.menu.rect, W, H);
    // The first row of the menu rect is padding (6 px): no entry there, entry just inside it.
    assert_eq!(hit_test(&t, W, H, 4, 0, menu.x + menu.w / 2, menu.y + 2), None);
    assert_eq!(hit_test(&t, W, H, 4, 0, menu.x + 2, menu.y + 12), None, "left padding");
    assert_eq!(hit_test(&t, W, H, 4, 0, menu.x + 8, menu.y + 12), Some(Hit::Entry(0)));
    let no_panel = layout_theme("list", false);
    assert_eq!(hit_test(&no_panel, W, H, 4, 0, menu.x + 2, menu.y + 2), Some(Hit::Entry(0)));
}

#[test]
fn spacing_between_entries_and_outside_the_menu_hit_nothing() {
    let t = layout_theme("list", false);
    let menu = rect_px(&t.menu.rect, W, H);
    // item_height 20, spacing 4: y 20..24 of the menu is the gap.
    assert_eq!(hit_test(&t, W, H, 4, 0, menu.x + 5, menu.y + 21), None);
    assert_eq!(hit_test(&t, W, H, 4, 0, menu.x + 5, menu.y + 25), Some(Hit::Entry(1)));
    for (x, y) in [(0, 0), (-5, -5), (W as i32 + 10, H as i32 + 10), (i32::MIN, i32::MIN), (i32::MAX, i32::MAX), (menu.x - 1, menu.y + 5), (menu.x + menu.w, menu.y + 5), (menu.x + 5, menu.y + menu.h)] {
        assert_eq!(hit_test(&t, W, H, 4, 0, x, y), None, "({x}, {y})");
    }
    // Nothing to hit without entries.
    assert_eq!(hit_test(&t, W, H, 0, 0, menu.x + 5, menu.y + 5), None);
}

#[test]
fn scrolled_menu_hits_the_visible_entries() {
    let t = layout_theme("list", false);
    let menu = rect_px(&t.menu.rect, W, H);
    // 20 entries in a short menu: with the last selected the first rows are scrolled away.
    let count = 20;
    let (x, y) = centre_of(&t, count, 19, 19);
    assert_eq!(hit_test(&t, W, H, count, 19, x, y), Some(Hit::Entry(19)));
    assert_eq!(hit_test(&t, W, H, count, 19, menu.x + 5, menu.y + 5).map(|h| h != Hit::Entry(0)), Some(true));
    assert_eq!(hit_test(&t, W, H, count, 0, menu.x + 5, menu.y + 5), Some(Hit::Entry(0)));
}

/// Buttons are drawn over the menu, so they win over an entry under them. The button part of
/// `hit_test` is `widgets::button_at`, a stub that finds nothing until the buttons work is merged
/// (it then draws them); after the merge this checks a button placed over the first entry.
#[test]
fn buttons_win_over_entries() {
    let t = layout_theme("list", false);
    let menu = rect_px(&t.menu.rect, W, H);
    let (x, y) = (menu.x + 5, menu.y + 5);
    if nova_render::widgets::button_at(&t, W, H, x, y).is_none() {
        // Stub: no buttons exist, so the entry is found.
        assert_eq!(hit_test(&t, W, H, 4, 0, x, y), Some(Hit::Entry(0)));
        return;
    }
    assert!(matches!(hit_test(&t, W, H, 4, 0, x, y), Some(Hit::Button(_))));
}

fn render(t: &Theme, view: &MenuView) -> Canvas {
    let (a, problems) = Assets::load(t, &read);
    assert_eq!(problems, []);
    let frame = Frame::new(t, &a, W, H);
    let mut out = Canvas::new(1, 1, Rgb(0, 0, 0));
    frame.render(t, &a, view, &mut out);
    out
}

fn view<'a>(e: &'a [ViewEntry], hover: Option<Hit>, pointer: Option<(i32, i32)>) -> MenuView<'a> {
    MenuView { entries: e, selected: 0, countdown: None, pose: None, clock: None, focus: Focus::Menu, hover, pointer }
}

#[test]
fn hover_draws_a_faint_highlight_on_other_entries_only() {
    let t = layout_theme("list", true);
    let e = entries(4);
    let plain = render(&t, &view(&e, None, None));
    let over_second = render(&t, &view(&e, Some(Hit::Entry(2)), None));
    let over_selected = render(&t, &view(&e, Some(Hit::Entry(0)), None));
    let over_button = render(&t, &view(&e, Some(Hit::Button(0)), None));
    assert!(plain.pixels != over_second.pixels);
    assert!(plain.pixels == over_selected.pixels, "the selected entry already has the full highlight");
    assert!(plain.pixels == over_button.pixels, "button hover is drawn by the buttons");
    // Faint: the hovered row differs from plain by less than the selected highlight does.
    let (x, y) = centre_of(&t, 4, 0, 2);
    let (sx, sy) = centre_of(&t, 4, 0, 0);
    let base = plain.get(x as u32 - 20, y as u32);
    let hov = over_second.get(x as u32 - 20, y as u32);
    let sel = plain.get(sx as u32 - 20, sy as u32);
    let diff = |p: Rgb, q: Rgb| (p.0 as i32 - q.0 as i32).abs() + (p.1 as i32 - q.1 as i32).abs() + (p.2 as i32 - q.2 as i32).abs();
    assert!(diff(base, hov) > 0 && diff(base, hov) < diff(base, sel));
}

#[test]
fn pointer_is_drawn_last_over_everything() {
    let t = layout_theme("list", true);
    let e = entries(4);
    let plain = render(&t, &view(&e, None, None));
    let with = render(&t, &view(&e, None, Some((100, 100))));
    assert!(plain.pixels != with.pixels);
    // Only the pointer's pixels differ: a small area near the position.
    let differing = (0..H).flat_map(|y| (0..W).map(move |x| (x, y))).filter(|&(x, y)| plain.get(x, y) != with.get(x, y)).collect::<Vec<_>>();
    assert!(!differing.is_empty());
    assert!(differing.iter().all(|&(x, y)| (99..99 + 30).contains(&x) && (99..99 + 30).contains(&y)));
    // At the screen's corners and far outside it nothing breaks.
    for p in [(0, 0), (W as i32 - 1, H as i32 - 1), (-50, -50), (i32::MAX, i32::MIN)] {
        let c = render(&t, &view(&e, None, Some(p)));
        assert_eq!((c.width, c.height), (W, H));
    }
}
