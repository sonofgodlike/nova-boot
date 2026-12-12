//! Resolving theme lengths and laying out the menu items.

use crate::canvas::PxRect;
use crate::theme::{Len, Menu, MenuLayout, Rect};
use alloc::vec::Vec;

fn to_i32(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// `round(pct / 100 * axis) + px`, saturating. A non-finite `pct` counts as 0.
pub fn resolve(len: &Len, axis: u32) -> i32 {
    let pct = if len.pct.is_finite() { len.pct } else { 0.0 };
    let v = pct as f64 / 100.0 * axis as f64;
    // `as` saturates, so huge values cannot overflow; round half away from zero.
    let rounded = if v >= 0.0 { (v + 0.5) as i64 } else { (v - 0.5) as i64 };
    to_i32(rounded.saturating_add(len.px as i64))
}

pub fn rect_px(r: &Rect, w: u32, h: u32) -> PxRect {
    PxRect { x: resolve(&r.x, w), y: resolve(&r.y, h), w: resolve(&r.w, w), h: resolve(&r.h, h) }
}

/// Places the menu items inside `area` and returns their rectangles (visible ones only) plus the
/// index of the first visible item. The window scrolls so `selected` is always visible.
///
/// `List` stacks items of `item_height` with `spacing` from the top of `area`. `Row` places items
/// `item_height` wide and high from left to right, centred horizontally in `area`. An
/// `item_height` of 0 counts as 1. Empty or negative areas give no rectangles.
pub fn menu_items(menu: &Menu, area: PxRect, count: usize, selected: usize) -> (Vec<PxRect>, usize) {
    if count == 0 || area.w <= 0 || area.h <= 0 {
        return (Vec::new(), 0);
    }
    let ih = (menu.item_height as i64).max(1);
    let sp = menu.spacing as i64;
    let step = ih + sp;
    let along = if menu.layout == MenuLayout::List { area.h } else { area.w } as i64;
    // How many items fit; always at least one so the selection can be shown.
    let fit = ((along + sp) / step).max(1);
    let visible = (count as i64).min(fit) as usize;
    let selected = selected.min(count - 1);
    let first = if selected < visible { 0 } else { selected + 1 - visible };

    let used = visible as i64 * step - sp;
    let mut rects = Vec::with_capacity(visible);
    for i in 0..visible as i64 {
        let off = i * step;
        rects.push(match menu.layout {
            MenuLayout::List => PxRect {
                x: area.x,
                y: to_i32(area.y as i64 + off),
                w: area.w,
                h: to_i32(ih),
            },
            // Grid positions are built by the renderer task.
            MenuLayout::Row | MenuLayout::Grid => PxRect {
                x: to_i32(area.x as i64 + (area.w as i64 - used) / 2 + off),
                y: area.y,
                w: to_i32(ih),
                h: to_i32(ih),
            },
        });
    }
    (rects, first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Box_, Rgb};
    use alloc::string::String;

    fn menu(layout: MenuLayout, item_height: u16, spacing: u16) -> Menu {
        let len = Len { pct: 0.0, px: 0 };
        Menu {
            rect: Rect { x: len, y: len, w: len, h: len },
            layout,
            item_height,
            spacing,
            font: String::new(),
            size: 16,
            color: Rgb(255, 255, 255),
            selected_color: Rgb(0, 0, 0),
            highlight: Box_ { color: Rgb(255, 255, 0), opacity: 100, radius: 0, padding: 0 },
            panel: None,
            icon_size: 0,
            show_icons: false,
            highlight_style: Default::default(),
            columns: 4,
        }
    }

    fn area(x: i32, y: i32, w: i32, h: i32) -> PxRect {
        PxRect { x, y, w, h }
    }

    #[test]
    fn resolve_values() {
        assert_eq!(resolve(&Len { pct: 50.0, px: -10 }, 1600), 790);
        assert_eq!(resolve(&Len { pct: 0.0, px: 7 }, 1600), 7);
        assert_eq!(resolve(&Len { pct: 100.0, px: 0 }, 1080), 1080);
        assert_eq!(resolve(&Len { pct: 33.3, px: 0 }, 100), 33);
        assert_eq!(resolve(&Len { pct: -50.0, px: 0 }, 101), -51, "rounds half away from zero");
    }

    #[test]
    fn resolve_never_panics() {
        for pct in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            assert_eq!(resolve(&Len { pct, px: 5 }, 1600), 5);
        }
        assert_eq!(resolve(&Len { pct: 1e30, px: i32::MAX }, u32::MAX), i32::MAX);
        assert_eq!(resolve(&Len { pct: -1e30, px: i32::MIN }, u32::MAX), i32::MIN);
        assert_eq!(resolve(&Len { pct: 50.0, px: i32::MAX }, 0), i32::MAX);
    }

    #[test]
    fn rect_px_resolves_each_axis() {
        let r = Rect {
            x: Len { pct: 25.0, px: 0 },
            y: Len { pct: 10.0, px: 5 },
            w: Len { pct: 50.0, px: -20 },
            h: Len { pct: 50.0, px: 0 },
        };
        assert_eq!(rect_px(&r, 800, 600), area(200, 65, 380, 300));
    }

    #[test]
    fn list_items_and_scroll() {
        let m = menu(MenuLayout::List, 48, 8);
        // 5 * 48 + 4 * 8 = 272 fits exactly five items.
        let (rects, first) = menu_items(&m, area(10, 20, 300, 272), 12, 9);
        assert_eq!((rects.len(), first), (5, 5));
        assert_eq!(rects[0], area(10, 20, 300, 48));
        assert_eq!(rects[1].y, 20 + 56);
        assert_eq!(rects[4].y, 20 + 4 * 56);
        let (rects, first) = menu_items(&m, area(10, 20, 300, 272), 12, 2);
        assert_eq!((rects.len(), first), (5, 0));
        let (_, first) = menu_items(&m, area(10, 20, 300, 272), 12, 11);
        assert_eq!(first, 7);
        // Everything fits: no scrolling.
        let (rects, first) = menu_items(&m, area(0, 0, 300, 1000), 3, 2);
        assert_eq!((rects.len(), first), (3, 0));
        // Selection past the end is clamped.
        let (_, first) = menu_items(&m, area(10, 20, 300, 272), 12, 99);
        assert_eq!(first, 7);
    }

    #[test]
    fn row_items_centered() {
        let m = menu(MenuLayout::Row, 100, 20);
        let (rects, first) = menu_items(&m, area(0, 50, 500, 100), 3, 0);
        assert_eq!(first, 0);
        assert_eq!(rects, [area(80, 50, 100, 100), area(200, 50, 100, 100), area(320, 50, 100, 100)]);
        // Only 3 fit in 340 px; the window follows the selection.
        let (rects, first) = menu_items(&m, area(0, 0, 340, 100), 6, 4);
        assert_eq!((rects.len(), first), (3, 2));
        assert_eq!(rects[0].x, 0);
        assert_eq!(rects[2].x + rects[2].w, 340);
    }

    #[test]
    fn zero_area_no_panic() {
        for layout in [MenuLayout::List, MenuLayout::Row] {
            let m = menu(layout, 48, 8);
            for a in [area(0, 0, 0, 0), area(0, 0, -5, 100), area(0, 0, 100, -5), area(0, 0, 0, 100)] {
                assert_eq!(menu_items(&m, a, 5, 2), (Vec::new(), 0));
            }
            assert_eq!(menu_items(&m, area(0, 0, 100, 100), 0, 0), (Vec::new(), 0));
        }
    }

    #[test]
    fn zero_item_height_and_tiny_area() {
        for layout in [MenuLayout::List, MenuLayout::Row] {
            let m = menu(layout, 0, 0);
            let (rects, first) = menu_items(&m, area(0, 0, 10, 10), 4, 3);
            assert_eq!(rects.len(), 4);
            assert_eq!(first, 0);
            assert!(rects.iter().all(|r| r.w >= 1 && r.h >= 1));
            // Area smaller than one item still shows the selected one.
            let m = menu(layout, 48, 8);
            let (rects, first) = menu_items(&m, area(0, 0, 10, 10), 5, 3);
            assert_eq!((rects.len(), first), (1, 3));
        }
    }

    #[test]
    fn extreme_values_no_panic_or_hang() {
        let mut m = menu(MenuLayout::List, u16::MAX, u16::MAX);
        let (rects, _) = menu_items(&m, area(i32::MAX, i32::MAX, i32::MAX, i32::MAX), 3, 1);
        assert!(!rects.is_empty());
        m.layout = MenuLayout::Row;
        let (rects, _) = menu_items(&m, area(i32::MIN, i32::MIN, i32::MAX, i32::MAX), 3, 1);
        assert!(!rects.is_empty());
        m.item_height = 0;
        m.spacing = 0;
        let (rects, _) = menu_items(&m, area(0, 0, i32::MAX, i32::MAX), 1000, 999);
        assert_eq!(rects.len(), 1000);
    }
}
