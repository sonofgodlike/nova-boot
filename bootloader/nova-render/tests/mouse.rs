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

/// Buttons are drawn over the menu, so a button over an entry wins; beside it the entry is hit.
#[test]
fn buttons_win_over_entries() {
    let t = theme_with(|v| {
        v["menu"]["layout"] = "list".into();
        v["menu"]["panel"] = serde_json::Value::Null;
        let font = v["menu"]["font"].clone();
        let b = serde_json::json!({ "color": "#202020", "opacity": 80, "radius": 8, "padding": 4 });
        // 100 x 30 px at the menu's top left corner (30% / 30%), over entries 0 and part of 1.
        v["buttons"] = serde_json::json!([{
            "rect": { "x": {"pct": 30.0, "px": 0}, "y": {"pct": 30.0, "px": 0}, "w": {"pct": 0.0, "px": 100}, "h": {"pct": 0.0, "px": 30} },
            "text": "Off", "font": font, "size": 14, "color": "#ffffff", "box": b, "focus_color": "#000000", "focus_box": b,
            "action": { "kind": "poweroff" } }]);
    });
    let menu = rect_px(&t.menu.rect, W, H);
    assert_eq!(hit_test(&t, W, H, 4, 0, menu.x + 5, menu.y + 5), Some(Hit::Button(0)), "over entry 0");
    assert_eq!(hit_test(&t, W, H, 4, 0, menu.x + 5, menu.y + 25), Some(Hit::Button(0)), "over the gap and entry 1's top");
    assert_eq!(hit_test(&t, W, H, 4, 0, menu.x + 150, menu.y + 5), Some(Hit::Entry(0)), "right of the button the entry is hit");
    assert_eq!(hit_test(&t, W, H, 4, 0, menu.x + 5, menu.y + 50), Some(Hit::Entry(2)), "below it too");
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

#[test]
fn theme_list_rows_are_found_by_position() {
    use nova_render::widgets::theme_list_row_at;
    let t = layout_theme("list", true);
    let (a, _) = Assets::load(&t, &read);
    let names: Vec<String> = ["Default", "space", "retro"].iter().map(|s| s.to_string()).collect();
    let mut found = Vec::new();
    for y in 0..H as i32 {
        let r = theme_list_row_at(&t, &a, W, H, &names, 0, W as i32 / 2, y);
        if r.is_some() && found.last() != Some(&r) {
            found.push(r);
        }
    }
    // Rows 0, 1, 2 in order (with gaps between them), nothing above or below the list.
    let rows: Vec<usize> = found.iter().flatten().copied().collect();
    assert_eq!(rows, [0, 1, 2]);
    assert_eq!(theme_list_row_at(&t, &a, W, H, &names, 0, 0, 0), None);
    assert_eq!(theme_list_row_at(&t, &a, W, H, &[], 0, 320, 180), None);
    assert_eq!(theme_list_row_at(&t, &a, W, H, &names, 0, i32::MIN, i32::MAX), None);
}
