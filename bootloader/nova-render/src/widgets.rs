//! Buttons and labels placed anywhere on the screen, the keyboard focus moving between the menu
//! and the buttons, what pressing a button does, and the theme list overlay.

use crate::assets::{draw_image_alpha, Assets, Image};
use crate::canvas::{opacity_to_alpha, Canvas, PxRect};
use crate::layout::rect_px;
use crate::scene::{Focus, Hit, MenuView, ViewEntry};
use crate::text::{draw_text_alpha, fit_text, measure};
use crate::theme::{Align, Box_, ButtonAction, Rgb, Theme};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Where each of `theme.buttons` is on a `w` x `h` screen, in order.
pub fn button_rects(theme: &Theme, w: u32, h: u32) -> Vec<PxRect> {
    theme.buttons.iter().map(|b| rect_px(&b.rect, w, h)).collect()
}

/// The button under (`x`, `y`), if any (the last drawn wins).
pub fn button_at(theme: &Theme, w: u32, h: u32, x: i32, y: i32) -> Option<usize> {
    button_rects(theme, w, h).iter().rposition(|r| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h)
}

/// `text` with `{time}` replaced by the clock as "hh:mm" (by nothing without a clock).
pub fn with_time(text: &str, clock: Option<(u8, u8)>) -> String {
    match clock {
        _ if !text.contains("{time}") => text.to_string(),
        Some((hh, mm)) => text.replace("{time}", &format!("{hh:02}:{mm:02}")),
        None => text.replace("{time}", ""),
    }
}

/// The focus after Tab (`back` false) or Shift+Tab (`back` true) with `buttons` buttons:
/// Menu, button 0, button 1, ..., the last button, Menu again; Shift+Tab goes the other way.
/// A focus on a button that no longer exists counts as the menu.
pub fn next_focus(focus: Focus, buttons: usize, back: bool) -> Focus {
    let at = match focus {
        Focus::Button(i) if i < buttons => i + 1,
        _ => 0,
    };
    // Positions 0 (the menu) to `buttons` (the last button), going round.
    let n = buttons + 1;
    let next = if back { (at + n - 1) % n } else { (at + 1) % n };
    if next == 0 {
        Focus::Menu
    } else {
        Focus::Button(next - 1)
    }
}

/// The button Enter presses: the one with the keyboard focus (set by Tab and Shift+Tab only;
/// where the mouse pointer is does not matter), or `None` when the menu has the focus (Enter
/// boots the selected entry). A focus on a button that no longer exists counts as the menu.
pub fn enter_button(focus: Focus, buttons: usize) -> Option<usize> {
    match focus {
        Focus::Button(i) if i < buttons => Some(i),
        _ => None,
    }
}

/// What pressing a button asks the bootloader to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// Nothing to do (a `boot` button whose entry is not in the menu).
    Nothing,
    PowerOff,
    Restart,
    /// Restart into the firmware settings.
    Firmware,
    /// Start the menu entry at this index.
    Run(usize),
    /// Switch to the next theme on the drive.
    NextTheme,
    /// Open the theme list.
    ThemeList,
}

/// What `action` does with the menu `entries`: a `boot` button starts the first entry whose title
/// matches (ignoring ASCII case and spaces around it).
pub fn press(action: &ButtonAction, entries: &[ViewEntry]) -> Press {
    match action {
        ButtonAction::Poweroff => Press::PowerOff,
        ButtonAction::Restart => Press::Restart,
        ButtonAction::Firmware => Press::Firmware,
        ButtonAction::Boot { title } => {
            let want = title.trim();
            match entries.iter().position(|e| e.title.trim().eq_ignore_ascii_case(want)) {
                Some(i) if !want.is_empty() => Press::Run(i),
                _ => Press::Nothing,
            }
        }
        ButtonAction::Theme { next: true } => Press::NextTheme,
        ButtonAction::Theme { next: false } => Press::ThemeList,
    }
}

/// `a` (0-255) faded by `f` (0-255).
fn fade(a: u8, f: u8) -> u8 {
    ((a as u32 * f as u32 + 127) / 255) as u8
}

fn clamp_rect(x: i64, y: i64, w: i64, h: i64) -> PxRect {
    let c = |v: i64| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    PxRect { x: c(x), y: c(y), w: c(w), h: c(h) }
}

fn inset(r: PxRect, p: u16) -> PxRect {
    let p = p as i64;
    clamp_rect(r.x as i64 + p, r.y as i64 + p, r.w as i64 - 2 * p, r.h as i64 - 2 * p)
}

/// The box behind a button or label, faded by `a`. (The glass look plugs in here.)
pub fn draw_box(out: &mut Canvas, r: PxRect, b: &Box_, a: u8) {
    if let Some(g) = &b.glass {
        crate::glass::draw_glass(out, r, b.radius, b, g, a);
        return;
    }
    let alpha = fade(opacity_to_alpha(b.opacity), a);
    if alpha > 0 {
        out.fill_round_rect_alpha(r, b.radius, b.color, alpha);
    }
}

/// An image (scaled to the height of `inner`, kept inside its width) followed by `text`, centred
/// vertically in `inner` and placed across it as `align` says, faded by `a`.
#[allow(clippy::too_many_arguments)]
fn draw_content(out: &mut Canvas, assets: &Assets, inner: PxRect, image: Option<&Image>, text: &str, font: &str, size: u16, color: Rgb, align: Align, a: u8) {
    if a == 0 || inner.w <= 0 || inner.h <= 0 {
        return;
    }
    let (iw, ih) = (inner.w as i64, inner.h as i64);
    let pic = image.filter(|img| img.width > 0 && img.height > 0).map(|img| {
        let (w, h) = (img.width as i64, img.height as i64);
        let (pw, ph) = if w * ih / h <= iw { (w * ih / h, ih) } else { (iw, h * iw / w) };
        (img, pw.max(1), ph.max(1))
    });
    let gap = if pic.is_some() && !text.is_empty() { size as i64 / 2 } else { 0 };
    let room = iw - pic.map_or(0, |(_, w, _)| w) - gap;
    let shown = if text.is_empty() || room <= 0 { String::new() } else { fit_text(assets, font, size, text, room.min(i32::MAX as i64) as i32) };
    let (tw, th) = if shown.is_empty() { (0, 0) } else { measure(assets, font, size, &shown) };
    let total = pic.map_or(0, |(_, w, _)| w) + if shown.is_empty() { 0 } else { gap + tw as i64 };
    let mut x = match align {
        Align::Left => inner.x as i64,
        Align::Center => inner.x as i64 + (iw - total) / 2,
        Align::Right => inner.x as i64 + iw - total,
    };
    if let Some((img, pw, ph)) = pic {
        draw_image_alpha(out, img, clamp_rect(x, inner.y as i64 + (ih - ph) / 2, pw, ph), a);
        x += pw + gap;
    }
    if !shown.is_empty() {
        let y = inner.y as i64 + (ih - th as i64) / 2;
        draw_text_alpha(out, assets, font, size, &shown, x.clamp(i32::MIN as i64, i32::MAX as i64) as i32, y.clamp(i32::MIN as i64, i32::MAX as i64) as i32, color, a);
    }
}

/// Draws every label (box, image, text with `{time}` filled in), faded by `a`, each clipped to its
/// rect.
pub fn draw_labels(out: &mut Canvas, theme: &Theme, assets: &Assets, view: &MenuView, a: u8) {
    if a == 0 {
        return;
    }
    let (w, h) = (out.width, out.height);
    for l in &theme.labels {
        let r = rect_px(&l.rect, w, h);
        if r.w <= 0 || r.h <= 0 {
            continue;
        }
        out.set_clip(Some(r));
        if let Some(b) = &l.r#box {
            draw_box(out, r, b, a);
        }
        let inner = inset(r, l.r#box.as_ref().map_or(0, |b| b.padding));
        let text = with_time(l.text.as_deref().unwrap_or(""), view.clock);
        let image = l.image.as_deref().and_then(|name| assets.image(name));
        draw_content(out, assets, inner, image, &text, &l.font, l.size, l.color, l.align, a);
    }
    out.set_clip(None);
}

/// Whether button `i` shows its focus look: it has the keyboard focus or the pointer is over it.
pub fn button_focused(view: &MenuView, i: usize) -> bool {
    view.focus == Focus::Button(i) || view.hover == Some(Hit::Button(i))
}

/// Draws every button (box, image left of the text, centred), with the focus look on the focused
/// or hovered one, faded by `a`, each clipped to its rect.
pub fn draw_buttons(out: &mut Canvas, theme: &Theme, assets: &Assets, view: &MenuView, a: u8) {
    if a == 0 {
        return;
    }
    let (w, h) = (out.width, out.height);
    for (i, b) in theme.buttons.iter().enumerate() {
        let r = rect_px(&b.rect, w, h);
        if r.w <= 0 || r.h <= 0 {
            continue;
        }
        let focused = button_focused(view, i);
        let (bx, color) = if focused { (&b.focus_box, b.focus_color) } else { (&b.r#box, b.color) };
        out.set_clip(Some(r));
        draw_box(out, r, bx, a);
        let image = b.image.as_deref().and_then(|name| assets.image(name));
        let text = with_time(b.text.as_deref().unwrap_or(""), view.clock);
        draw_content(out, assets, inset(r, bx.padding), image, &text, &b.font, b.size, color, Align::Center, a);
    }
    out.set_clip(None);
}

/// Most theme names the list shows at once; more scroll.
const LIST_ROWS: usize = 8;

/// The theme list: the screen dimmed, a centred rounded box with a heading and `names`, the
/// `selected` one marked with the menu's highlight, in the menu's font, size and colours. The box
/// is the menu panel's look, or a dark box when the menu has no panel.
pub fn draw_theme_list(out: &mut Canvas, theme: &Theme, assets: &Assets, names: &[String], selected: usize) {
    let (w, h) = (out.width as i64, out.height as i64);
    if w <= 0 || h <= 0 {
        return;
    }
    out.set_clip(None);
    out.fill_rect_alpha(clamp_rect(0, 0, w, h), Rgb(0, 0, 0), 128);
    let m = &theme.menu;
    let (font, size) = (m.font.as_str(), m.size);
    let l = list_layout(theme, assets, w, h, names, selected);
    let (r, inner, text_h, row_h, gap, first, selected) = (l.r, l.inner, l.text_h, l.row_h, l.gap, l.first, l.selected);
    out.set_clip(Some(r));
    draw_box(out, r, l.panel(theme), 255);
    let max_w = (inner.w as i64 - 2 * m.highlight.padding as i64).clamp(0, i32::MAX as i64) as i32;
    let title = fit_text(assets, font, size, "Themes", inner.w.max(0));
    let tw = measure(assets, font, size, &title).0 as i64;
    draw_text_alpha(out, assets, font, size, &title, (inner.x as i64 + (inner.w as i64 - tw) / 2) as i32, inner.y, m.color, 160);
    let mut y = l.rows_y;
    for (i, name) in names.iter().enumerate().skip(first).take(LIST_ROWS) {
        let row = clamp_rect(inner.x as i64, y, inner.w as i64, row_h);
        let colour = if i == selected {
            draw_box(out, row, &m.highlight, 255);
            m.selected_color
        } else {
            m.color
        };
        let shown = fit_text(assets, font, size, name, max_w);
        let ty = y + (row_h - text_h as i64) / 2;
        draw_text_alpha(out, assets, font, size, &shown, row.x + m.highlight.padding as i32, ty as i32, colour, 255);
        y += row_h + gap;
    }
    out.set_clip(None);
}

/// Where the theme list puts its box and rows (shared by drawing and the mouse).
struct ListLayout {
    r: PxRect,
    inner: PxRect,
    text_h: i32,
    row_h: i64,
    gap: i64,
    first: usize,
    selected: usize,
    /// Top of the first shown row.
    rows_y: i64,
}

impl ListLayout {
    fn panel<'a>(&self, theme: &'a Theme) -> &'a Box_ {
        theme.menu.panel.as_ref().filter(|p| p.opacity >= 60).unwrap_or(&DARK_LIST)
    }
}

const DARK_LIST: Box_ = Box_ { color: Rgb(16, 16, 16), opacity: 90, radius: 16, padding: 20, glass: None };

fn list_layout(theme: &Theme, assets: &Assets, w: i64, h: i64, names: &[String], selected: usize) -> ListLayout {
    let m = &theme.menu;
    let panel = m.panel.as_ref().filter(|p| p.opacity >= 60).unwrap_or(&DARK_LIST);
    let (font, size) = (m.font.as_str(), m.size);
    let heading = "Themes";
    let (_, text_h) = measure(assets, font, size, heading);
    let row_h = (m.item_height as i64).max(text_h as i64 + 2 * m.highlight.padding as i64).max(1);
    let gap = m.spacing as i64;
    let pad = panel.padding as i64;
    let rows = names.len().clamp(1, LIST_ROWS) as i64;
    let widest = names.iter().map(|n| measure(assets, font, size, n).0 as i64).chain([measure(assets, font, size, heading).0 as i64]).max().unwrap_or(0);
    let bw = (widest + 2 * pad + 2 * m.highlight.padding as i64).clamp((w / 4).min(320), w * 9 / 10);
    let bh = (2 * pad + text_h as i64 + gap + rows * (row_h + gap) - gap).min(h * 9 / 10);
    let r = clamp_rect((w - bw) / 2, (h - bh) / 2, bw, bh);
    let inner = inset(r, panel.padding);
    let selected = selected.min(names.len().saturating_sub(1));
    let first = (selected + 1).saturating_sub(LIST_ROWS);
    ListLayout { r, inner, text_h, row_h, gap, first, selected, rows_y: inner.y as i64 + text_h as i64 + gap }
}

/// The theme list's row under (`x`, `y`) on a `w` x `h` screen, when the list shows `names` with
/// `selected` marked (the mouse picks a theme with this).
pub fn theme_list_row_at(theme: &Theme, assets: &Assets, w: u32, h: u32, names: &[String], selected: usize, x: i32, y: i32) -> Option<usize> {
    if names.is_empty() || w == 0 || h == 0 {
        return None;
    }
    let l = list_layout(theme, assets, w as i64, h as i64, names, selected);
    let mut top = l.rows_y;
    for i in l.first..names.len().min(l.first + LIST_ROWS) {
        let row = clamp_rect(l.inner.x as i64, top, l.inner.w as i64, l.row_h);
        if x >= row.x && y >= row.y && (x as i64) < row.x as i64 + row.w as i64 && (y as i64) < row.y as i64 + row.h as i64 {
            return Some(i);
        }
        top += l.row_h + l.gap;
    }
    None
}

/// A short message in a dark rounded box near the bottom of the screen, centred, in the menu's
/// font (cut to fit the screen).
pub fn draw_notice(out: &mut Canvas, theme: &Theme, assets: &Assets, text: &str) {
    let (w, h) = (out.width as i64, out.height as i64);
    if w <= 0 || h <= 0 || text.is_empty() {
        return;
    }
    out.set_clip(None);
    let (font, size) = (theme.menu.font.as_str(), theme.menu.size.min(24));
    let pad = 12i64;
    let shown = fit_text(assets, font, size, text, (w * 9 / 10 - 2 * pad).clamp(0, i32::MAX as i64) as i32);
    let (tw, th) = measure(assets, font, size, &shown);
    let (bw, bh) = (tw as i64 + 2 * pad, th as i64 + 2 * pad);
    let r = clamp_rect((w - bw) / 2, h - bh - h / 20, bw, bh);
    out.set_clip(Some(r));
    draw_box(out, r, &Box_ { color: Rgb(16, 16, 16), opacity: 90, radius: 10, padding: 0, glass: None }, 255);
    draw_text_alpha(out, assets, font, size, &shown, (r.x as i64 + pad) as i32, (r.y as i64 + pad) as i32, Rgb(255, 255, 255), 255);
    out.set_clip(None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Frame, MenuView};
    use crate::theme::{parse_theme, Len, Rect};
    use alloc::vec;
    use std::path::PathBuf;

    fn theme_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/themes/basic")
    }

    fn read(name: &str) -> Option<Vec<u8>> {
        std::fs::read(theme_dir().join(name)).ok()
    }

    /// The basic theme with a power-off button top right (an icon and a text) and a label with
    /// the time.
    fn theme() -> Theme {
        let mut v: serde_json::Value = serde_json::from_slice(&read("theme.json").unwrap()).unwrap();
        let font = v["menu"]["font"].clone();
        let icon = v["icons"]["reboot"].clone();
        let b = serde_json::json!({ "color": "#202020", "opacity": 80, "radius": 8, "padding": 4 });
        let f = serde_json::json!({ "color": "#ffffff", "opacity": 100, "radius": 8, "padding": 4 });
        v["buttons"] = serde_json::json!([
            { "rect": { "x": {"pct": 100.0, "px": -110}, "y": {"pct": 0.0, "px": 10}, "w": {"pct": 0.0, "px": 100}, "h": {"pct": 0.0, "px": 30} },
              "image": icon, "text": "Off", "font": font, "size": 14, "color": "#ffffff", "box": b, "focus_color": "#000000", "focus_box": f,
              "action": { "kind": "poweroff" } },
            { "rect": { "x": {"pct": 0.0, "px": 10}, "y": {"pct": 100.0, "px": -40}, "w": {"pct": 0.0, "px": 80}, "h": {"pct": 0.0, "px": 30} },
              "text": "Themes", "font": font, "size": 14, "color": "#ffffff", "box": b, "focus_color": "#000000", "focus_box": f,
              "action": { "kind": "theme" } }
        ]);
        v["labels"] = serde_json::json!([
            { "rect": { "x": {"pct": 0.0, "px": 10}, "y": {"pct": 0.0, "px": 10}, "w": {"pct": 0.0, "px": 120}, "h": {"pct": 0.0, "px": 24} },
              "text": "At {time}", "font": font, "size": 14, "color": "#ffff00", "align": "left" }
        ]);
        parse_theme(&v.to_string()).unwrap()
    }

    fn entries() -> Vec<ViewEntry> {
        ["CachyOS", "Windows Boot Manager", "Firmware settings", "Reboot"].iter().map(|t| ViewEntry { title: (*t).into(), icon: None }).collect()
    }

    fn render(t: &Theme, a: &Assets, focus: Focus, hover: Option<Hit>, clock: Option<(u8, u8)>) -> Canvas {
        let e = entries();
        let frame = Frame::new(t, a, 320, 180);
        let mut out = Canvas::new(1, 1, Rgb(0, 0, 0));
        frame.render(t, a, &MenuView { entries: &e, selected: 0, countdown: Some(5), pose: None, clock, focus, hover, pointer: None }, &mut out);
        out
    }

    fn region(c: &Canvas, r: PxRect) -> Vec<u32> {
        let mut px = Vec::new();
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                px.push(c.pixels[(y as u32 * c.width + x as u32) as usize]);
            }
        }
        px
    }

    #[test]
    fn button_rects_resolve_like_the_menu() {
        let t = theme();
        assert_eq!(button_rects(&t, 320, 180), vec![PxRect { x: 210, y: 10, w: 100, h: 30 }, PxRect { x: 10, y: 140, w: 80, h: 30 }]);
        assert_eq!(button_rects(&t, 1000, 500)[0], PxRect { x: 890, y: 10, w: 100, h: 30 });
        let mut t2 = t.clone();
        t2.buttons[0].rect = Rect { x: Len { pct: 10.0, px: 1 }, y: Len { pct: 50.0, px: -2 }, w: Len { pct: 25.0, px: 0 }, h: Len { pct: 0.0, px: 7 } };
        assert_eq!(button_rects(&t2, 200, 100)[0], rect_px(&t2.buttons[0].rect, 200, 100));
        assert_eq!(button_at(&t, 320, 180, 215, 15), Some(0));
        assert_eq!(button_at(&t, 320, 180, 310, 15), None);
        assert_eq!(button_at(&t, 320, 180, 10, 169), Some(1));
        assert!(button_rects(&theme_with_no_widgets(), 320, 180).is_empty());
    }

    fn theme_with_no_widgets() -> Theme {
        let mut t = theme();
        t.buttons.clear();
        t.labels.clear();
        t
    }

    #[test]
    fn buttons_and_labels_are_drawn_and_focus_shows() {
        let t = theme();
        let (a, problems) = Assets::load(&t, &read);
        assert_eq!(problems, []);
        let plain = render(&theme_with_no_widgets(), &a, Focus::Menu, None, None);
        let drawn = render(&t, &a, Focus::Menu, None, Some((9, 41)));
        let [b0, b1] = [button_rects(&t, 320, 180)[0], button_rects(&t, 320, 180)[1]];
        let label = PxRect { x: 10, y: 10, w: 120, h: 24 };
        for r in [b0, b1, label] {
            assert_ne!(region(&plain, r), region(&drawn, r), "{r:?}");
        }
        // Nothing outside them changes.
        let menu = rect_px(&t.menu.rect, 320, 180);
        assert_eq!(region(&plain, menu), region(&drawn, menu));
        // Focus by keyboard or by pointer gives the focus look on that button only.
        let focused = render(&t, &a, Focus::Button(0), None, Some((9, 41)));
        let hovered = render(&t, &a, Focus::Menu, Some(Hit::Button(0)), Some((9, 41)));
        assert_ne!(region(&focused, b0), region(&drawn, b0));
        assert_eq!(region(&focused, b1), region(&drawn, b1));
        // Hovering gives the button the same look, but leaves the menu highlight alone; keyboard
        // focus on a button dims the highlight (Enter will not boot the entry).
        assert_eq!(region(&focused, b0), region(&hovered, b0));
        assert_eq!(region(&hovered, menu), region(&drawn, menu));
        assert_ne!(region(&focused, menu), region(&drawn, menu));
        let second = render(&t, &a, Focus::Button(1), None, Some((9, 41)));
        assert_eq!(region(&second, b0), region(&drawn, b0));
        assert_ne!(region(&second, b1), region(&drawn, b1));
        // The label shows the time.
        let other_time = render(&t, &a, Focus::Menu, None, Some((10, 0)));
        assert_ne!(region(&other_time, label), region(&drawn, label));
        assert_eq!(region(&other_time, b0), region(&drawn, b0));
    }

    #[test]
    fn widgets_fade_with_the_entrance_and_odd_rects_do_not_panic() {
        let mut t = theme();
        let (a, _) = Assets::load(&t, &read);
        for rect in [
            Rect { x: Len { pct: 0.0, px: i32::MAX }, y: Len { pct: 0.0, px: i32::MIN }, w: Len { pct: 0.0, px: i32::MAX }, h: Len { pct: 0.0, px: i32::MAX } },
            Rect { x: Len { pct: -50.0, px: 0 }, y: Len { pct: 0.0, px: 0 }, w: Len { pct: 1000.0, px: 0 }, h: Len { pct: 0.0, px: 1 } },
            Rect { x: Len { pct: 0.0, px: 0 }, y: Len { pct: 0.0, px: 0 }, w: Len { pct: 0.0, px: -5 }, h: Len { pct: 0.0, px: 40 } },
        ] {
            t.buttons[0].rect = rect;
            t.labels[0].rect = rect;
            let _ = render(&t, &a, Focus::Button(0), None, None);
        }
        let mut out = Canvas::new(320, 180, Rgb(0, 0, 0));
        let t = theme();
        let e = entries();
        let view = MenuView { entries: &e, selected: 0, countdown: None, pose: None, clock: None, focus: Focus::Menu, hover: None, pointer: None };
        draw_buttons(&mut out, &t, &a, &view, 0);
        draw_labels(&mut out, &t, &a, &view, 0);
        assert!(out.pixels.iter().all(|&p| p == 0), "alpha 0 draws nothing");
        draw_buttons(&mut out, &t, &a, &view, 128);
        let half = region(&out, button_rects(&t, 320, 180)[0]);
        let mut full = Canvas::new(320, 180, Rgb(0, 0, 0));
        draw_buttons(&mut full, &t, &a, &view, 255);
        assert_ne!(half, region(&full, button_rects(&t, 320, 180)[0]));
    }

    #[test]
    fn enter_presses_only_the_keyboard_focused_button() {
        assert_eq!(enter_button(Focus::Menu, 3), None);
        assert_eq!(enter_button(Focus::Button(1), 3), Some(1));
        assert_eq!(enter_button(Focus::Button(3), 3), None);
    }

    #[test]
    fn focus_cycles_menu_buttons_menu() {
        use Focus::*;
        let mut f = Menu;
        let mut seen = vec![];
        for _ in 0..4 {
            f = next_focus(f, 3, false);
            seen.push(f);
        }
        assert_eq!(seen, [Button(0), Button(1), Button(2), Menu]);
        let mut seen = vec![];
        for _ in 0..4 {
            f = next_focus(f, 3, true);
            seen.push(f);
        }
        assert_eq!(seen, [Button(2), Button(1), Button(0), Menu]);
        // No buttons: the focus stays on the menu.
        assert_eq!(next_focus(Menu, 0, false), Menu);
        assert_eq!(next_focus(Menu, 0, true), Menu);
        // A focus on a button that went away (another theme) counts as the menu.
        assert_eq!(next_focus(Button(7), 2, false), Button(0));
        assert_eq!(next_focus(Button(7), 0, true), Menu);
        assert_eq!(next_focus(Menu, 1, true), Button(0));
    }

    #[test]
    fn actions_map_to_what_the_bootloader_does() {
        let e = entries();
        assert_eq!(press(&ButtonAction::Poweroff, &e), Press::PowerOff);
        assert_eq!(press(&ButtonAction::Restart, &e), Press::Restart);
        assert_eq!(press(&ButtonAction::Firmware, &e), Press::Firmware);
        assert_eq!(press(&ButtonAction::Theme { next: true }, &e), Press::NextTheme);
        assert_eq!(press(&ButtonAction::Theme { next: false }, &e), Press::ThemeList);
        let boot = |t: &str| press(&ButtonAction::Boot { title: t.into() }, &e);
        assert_eq!(boot("Windows Boot Manager"), Press::Run(1));
        assert_eq!(boot(" windows boot manager "), Press::Run(1));
        assert_eq!(boot("Reboot"), Press::Run(3));
        assert_eq!(boot("Haiku"), Press::Nothing);
        assert_eq!(boot(""), Press::Nothing);
        assert_eq!(press(&ButtonAction::Boot { title: "Reboot".into() }, &[]), Press::Nothing);
    }

    #[test]
    fn time_is_filled_in() {
        assert_eq!(with_time("At {time}", Some((9, 5))), "At 09:05");
        assert_eq!(with_time("At {time}", None), "At ");
        assert_eq!(with_time("plain", Some((1, 2))), "plain");
    }

    #[test]
    fn theme_list_marks_the_selected_name() {
        let t = theme();
        let (a, _) = Assets::load(&t, &read);
        let names: Vec<String> = ["Default", "Minecraft", "Space"].iter().map(|s| s.to_string()).collect();
        let draw = |sel: usize, names: &[String]| {
            let mut c = Canvas::new(320, 180, Rgb(40, 80, 120));
            draw_theme_list(&mut c, &t, &a, names, sel);
            c
        };
        let first = draw(0, &names);
        let second = draw(1, &names);
        assert!(first.pixels != second.pixels);
        assert!(first.pixels != Canvas::new(320, 180, Rgb(40, 80, 120)).pixels);
        // Centred: the corners are only dimmed.
        assert_eq!(first.get(0, 0), first.get(319, 179));
        // Many names, a huge selection, none at all, a tiny screen: no panic.
        let many: Vec<String> = (0..33).map(|i| format!("Theme {i} with a rather long name to cut")).collect();
        let _ = draw(32, &many);
        let _ = draw(usize::MAX, &many);
        let _ = draw(0, &[]);
        let mut tiny = Canvas::new(3, 2, Rgb(0, 0, 0));
        draw_theme_list(&mut tiny, &t, &a, &many, 5);
        let mut empty = Canvas::new(0, 0, Rgb(0, 0, 0));
        draw_theme_list(&mut empty, &t, &a, &many, 5);
    }

    #[test]
    fn notice_is_drawn_near_the_bottom() {
        let t = theme();
        let (a, _) = Assets::load(&t, &read);
        let mut c = Canvas::new(320, 180, Rgb(40, 80, 120));
        draw_notice(&mut c, &t, &a, "Theme \"space\" not used: theme.json is not valid");
        assert_eq!(c.get(0, 0), Rgb(40, 80, 120));
        assert_ne!(c.get(160, 160), Rgb(40, 80, 120));
        draw_notice(&mut c, &t, &a, &"long ".repeat(500));
        draw_notice(&mut Canvas::new(1, 1, Rgb(0, 0, 0)), &t, &a, "x");
        draw_notice(&mut Canvas::new(0, 0, Rgb(0, 0, 0)), &t, &a, "x");
    }
}
