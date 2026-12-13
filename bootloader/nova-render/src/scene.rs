//! Draws a whole boot screen: background, menu, title, countdown and hint.

use crate::anim::{alpha, ease, lerp, Pose, ONE};
use crate::assets::{draw_image_alpha, scale_into, Assets, Image};
use crate::canvas::{opacity_to_alpha, Canvas, PxRect, RoundMask};
use crate::glass::{draw_glass, draw_sweep};
use crate::layout::{place, rect_px, resolve};
use crate::motion::{Animation, Easing, EntranceStyle, ExitStyle, HighlightStyle};
use crate::text::{draw_text_alpha, fit_text, measure};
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
    /// Which part has the keyboard focus: the menu, or a button.
    pub focus: Focus,
    /// What the mouse pointer is over.
    pub hover: Option<Hit>,
    /// Where to draw the mouse pointer; `None` hides it.
    pub pointer: Option<(i32, i32)>,
}

/// Which part of the screen has the keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Focus {
    #[default]
    Menu,
    /// The button at this index of [`Theme::buttons`].
    Button(usize),
}

/// A thing on screen the pointer can be over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// Menu entry at this index.
    Entry(usize),
    /// Button at this index of [`Theme::buttons`].
    Button(usize),
}

/// The parts of a frame that stay the same for one theme and size: the background, scaled and
/// dimmed once, and the menu panel drawn over it once, so each frame only copies them.
pub struct Frame {
    background: Canvas,
    /// The background with the menu panel drawn on it, and where and how the panel was drawn.
    /// Used while the theme being rendered still has that panel in that place; the app keeps a
    /// frame while the menu is moved, and then the panel is drawn every frame instead.
    /// Not made when the background is live (an animated image or an effect): then the panel
    /// is drawn every frame anyway.
    with_panel: Option<(PxRect, Box_, Canvas)>,
    /// The panel's rounded corners worked out once, where and how they were worked out, so a
    /// panel drawn every frame costs no more than a plain fill.
    panel_mask: Option<(PxRect, Box_, RoundMask)>,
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
        let menu = rect_px(&theme.menu.rect, w, h);
        let panel_mask = theme.menu.panel.as_ref().map(|p| {
            background.set_clip(Some(menu));
            let mask = RoundMask::with_alpha(&background, menu, p.radius, opacity_to_alpha(p.opacity));
            background.set_clip(None);
            (menu, p.clone(), mask)
        });
        let live = bg.effect.is_some() || bg.image.as_deref().is_some_and(|name| assets.moves(name));
        // The panel is the first thing drawn over the background and does not change with the
        // selection, so drawing it here gives the same pixels as drawing it every frame.
        let with_panel = panel_mask.as_ref().filter(|_| !live).map(|(menu, p, mask)| {
            let mut c = background.clone();
            draw_panel(&mut c, *menu, p, 255, Some(mask));
            (*menu, p.clone(), c)
        });
        Frame { background, with_panel, panel_mask }
    }

    /// Draws the whole screen into `out`, which is resized to the frame's size.
    pub fn render(&self, theme: &Theme, assets: &Assets, view: &MenuView, out: &mut Canvas) {
        let (w, h) = (self.background.width, self.background.height);
        let motion = Motion { anim: &theme.animation, pose: view.pose, style: theme.menu.highlight_style };
        let bg = &theme.background;
        let time = view.pose.map_or(0, |p| p.time_ms);
        let moving = bg.image.as_deref().filter(|name| assets.moves(name));
        // A live background changes under the panel, and a fading panel differs from the baked
        // one: then the panel is drawn every frame.
        let still = moving.is_none() && bg.effect.is_none() && motion.chrome() == 255;
        // The panel as worked out in `new`, while the theme still has it there.
        let same_panel = |menu: &PxRect, panel: &Box_| theme.menu.panel.as_ref() == Some(panel) && rect_px(&theme.menu.rect, w, h) == *menu;
        let baked = self.with_panel.as_ref().filter(|(menu, panel, _)| still && same_panel(menu, panel));
        let mask = self.panel_mask.as_ref().filter(|(menu, panel, _)| same_panel(menu, panel)).map(|(_, _, m)| m);
        out.width = w;
        out.height = h;
        out.pixels.clear();
        out.pixels.extend_from_slice(&baked.map_or(&self.background, |(_, _, c)| c).pixels);
        out.set_clip(None);
        let all = rect(0, 0, w as i64, h as i64);
        if let Some(name) = moving {
            assets.draw_moving(out, name, time, bg.fit, bg.color, bg.dim);
        }
        if let Some(effect) = &bg.effect {
            crate::effects::draw_effect(out, effect, time, assets, &theme.menu.font);
        }
        out.set_clip(None);

        let chosen = draw_menu(out, theme, assets, view, baked.is_some(), mask, &motion);
        let chrome = motion.chrome();
        let with_time = |text: &str| crate::widgets::with_time(text, view.clock);
        if let Some(el) = &theme.title {
            draw_element(out, assets, el, &with_time(&el.text), chrome);
        }
        if let (Some(el), Some(secs)) = (&theme.countdown, view.countdown) {
            draw_element(out, assets, el, &with_time(&el.text.replace("%d", &secs.to_string())), chrome);
        }
        if let Some(el) = &theme.hint {
            draw_element(out, assets, el, &with_time(&el.text), chrome);
        }
        crate::widgets::draw_labels(out, theme, assets, view, chrome);
        crate::widgets::draw_buttons(out, theme, assets, view, chrome);

        if let Some(p) = motion.exit() {
            out.set_clip(None);
            out.fill_rect_alpha(all, Rgb(0, 0, 0), alpha(p));
            if let (ExitStyle::Zoom, Some((at, image)), true) = (theme.animation.exit.style, chosen, p > 0) {
                // Grows to three times its size, fading out over the second half.
                let grow = |v: i32| (v as i64 * (ONE as i64 + 2 * p.clamp(0, ONE) as i64) / ONE as i64) as i32;
                let (zw, zh) = (grow(at.w), grow(at.h));
                let z = rect(at.x as i64 - (zw - at.w) as i64 / 2, at.y as i64 - (zh - at.h) as i64 / 2, zw as i64, zh as i64);
                draw_image_alpha(out, image, z, alpha(2 * (ONE - p)));
            }
        }
        // Last, over everything (the exit fade too).
        if let Some((px, py)) = view.pointer {
            out.set_clip(None);
            crate::cursor::draw_pointer(out, &theme.pointer, assets, px, py);
        }
    }
}

/// Entries per row as `theme`'s menu lays out `count` entries on a `w` x `h` screen: the grid's
/// columns that fit (at most `menu.columns`), 1 for a list or row or when nothing is shown. The
/// boot menu's Up and Down move this many entries.
pub fn menu_columns(theme: &Theme, w: u32, h: u32, count: usize) -> usize {
    let m = &theme.menu;
    let area = inset(rect_px(&m.rect, w, h), m.panel.as_ref().map_or(0, |p| p.padding));
    place(m, area, count, 0).map_or(1, |p| p.columns())
}

/// What is under (`x`, `y`) on a `w` x `h` screen: a button (they are drawn over the menu, so they
/// win) or one of the `count` menu entries, laid out as [`Frame::render`] lays them out with
/// `selected` chosen (the menu scrolls to show it). `None` outside both.
pub fn hit_test(theme: &Theme, w: u32, h: u32, count: usize, selected: usize, x: i32, y: i32) -> Option<Hit> {
    if let Some(i) = crate::widgets::button_at(theme, w, h, x, y) {
        return Some(Hit::Button(i));
    }
    let m = &theme.menu;
    let menu = rect_px(&m.rect, w, h);
    let inside = |r: PxRect| x >= r.x && y >= r.y && (x as i64) < r.x as i64 + r.w as i64 && (y as i64) < r.y as i64 + r.h as i64;
    // The menu draws clipped to its rect: nothing outside it can be hit.
    if !inside(menu) {
        return None;
    }
    let placed = place(m, inset(menu, m.panel.as_ref().map_or(0, |p| p.padding)), count, selected)?;
    (placed.first..placed.first + placed.visible).find(|&i| inside(placed.rect(i))).map(Hit::Entry)
}

/// How far the animations have got in one frame. Without a pose everything is settled: as at the
/// end of every animation.
struct Motion<'a> {
    anim: &'a Animation,
    pose: Option<&'a Pose>,
    /// How the selection is marked, which some animations belong to.
    style: HighlightStyle,
}

/// How much the Pop style grows the selected item at most, per mille.
const POP_PERMILLE: i32 = 80;
/// How long the Shine style's sweep takes, in theme milliseconds.
const SWEEP_MS: u32 = 650;
/// The Bounce style's glide time when the theme sets none.
const BOUNCE_MS: u32 = 420;
/// A glide that overshoots its target and springs back.
const OUT_BACK: Easing = Easing([340, 1560, 640, 1000]);

impl Motion<'_> {
    /// Entrance progress of visible slot `slot`.
    fn entrance(&self, slot: usize) -> i32 {
        self.pose.map_or(ONE, |p| p.entrance(self.anim, slot))
    }

    /// Opacity (0-255) of the panel, title, countdown and hint: they fade in with the first item.
    fn chrome(&self) -> u8 {
        alpha(self.entrance(0))
    }

    /// How far entrance progress `e` moves an item from its place.
    fn offset(&self, e: i32) -> (i64, i64) {
        let away = self.anim.entrance.distance as i64 * (ONE - e) as i64 / ONE as i64;
        match self.anim.entrance.style {
            EntranceStyle::Rise => (0, away),
            EntranceStyle::Slide => (-away, 0),
            EntranceStyle::None | EntranceStyle::Fade => (0, 0),
        }
    }

    /// The previously selected item and the glide's progress, while the highlight glides.
    fn glide(&self, selected: usize) -> Option<(usize, i32)> {
        let p = self.pose?;
        let g = p.glide(self.anim);
        (p.from != selected && g != ONE).then_some((p.from, g))
    }

    /// Icon size in percent for item `i`: the selected one grows to `icon_scale`, the one
    /// selected before shrinks back.
    fn icon_scale(&self, i: usize, selected: usize) -> i32 {
        let full = self.anim.selected.icon_scale as i32;
        let p = self.pose.map_or(ONE, |p| p.select(self.anim));
        let grown = |s: i32| s + s * self.pop() / 1000;
        match self.pose {
            _ if i == selected => grown(lerp(100, full, p)),
            Some(pose) if pose.from == i => lerp(full, 100, p),
            _ => 100,
        }
    }

    /// Per mille the selected item's highlight and icon are grown by the Pop style: up to
    /// [`POP_PERMILLE`] half way through the selection animation, 0 before and after.
    fn pop(&self) -> i32 {
        let Some(p) = self.pose.filter(|_| self.anim_style_is(HighlightStyle::Pop)) else { return 0 };
        let dur = self.anim.selected.duration_ms as u32;
        if dur == 0 || p.since_select_ms >= dur {
            return 0;
        }
        let f = (p.since_select_ms as i64 * ONE as i64 / dur as i64) as i32;
        (POP_PERMILLE as i64 * (4 * f as i64 * (ONE - f) as i64 / ONE as i64) / ONE as i64) as i32
    }

    /// Progress (Q12) of the Shine style's sweep over the selected item, while it crosses.
    fn sweep(&self) -> Option<i32> {
        let p = self.pose.filter(|_| self.anim_style_is(HighlightStyle::Shine))?;
        (p.since_select_ms < SWEEP_MS).then(|| (p.since_select_ms as i64 * ONE as i64 / SWEEP_MS as i64) as i32)
    }

    /// The previously selected item and the Bounce style's glide progress (Q12, overshooting),
    /// while it plays. Takes the theme's glide time, or [`BOUNCE_MS`] when that is 0.
    fn bounce(&self, selected: usize) -> Option<(usize, i32)> {
        let p = self.pose.filter(|_| self.anim_style_is(HighlightStyle::Bounce))?;
        let dur = match self.anim.highlight.duration_ms {
            0 => BOUNCE_MS,
            d => d as u32,
        };
        (p.from != selected && p.since_select_ms < dur).then(|| (p.from, ease(&OUT_BACK, p.since_select_ms, dur)))
    }

    fn anim_style_is(&self, style: HighlightStyle) -> bool {
        self.style == style
    }

    fn breathe(&self) -> i32 {
        self.pose.map_or(ONE, |p| p.breathe(self.anim))
    }

    fn exit(&self) -> Option<i32> {
        self.pose.and_then(|p| p.exit(self.anim))
    }
}

/// `a` (0-255) faded by `f` (0-255).
fn fade(a: u8, f: u8) -> u8 {
    if f == 255 {
        a
    } else {
        ((a as u32 * f as u32 + 127) / 255) as u8
    }
}

fn shift(r: PxRect, (dx, dy): (i64, i64)) -> PxRect {
    rect(r.x as i64 + dx, r.y as i64 + dy, r.w as i64, r.h as i64)
}

/// `a` to `b` at progress `p`.
fn lerp_rect(a: PxRect, b: PxRect, p: i32) -> PxRect {
    PxRect { x: lerp(a.x, b.x, p), y: lerp(a.y, b.y, p), w: lerp(a.w, b.w, p), h: lerp(a.h, b.h, p) }
}

/// A pill: as round as the rect allows.
fn pill_radius(r: PxRect) -> u16 {
    (r.w.min(r.h).max(0) / 2) as u16
}

/// The Pill style's rect while gliding from `from` to `to` at progress `g`: the edge that leads
/// runs ahead of the one that trails, so the pill stretches along the way and is `to` at the end.
fn stretch_rect(from: PxRect, to: PxRect, g: i32) -> PxRect {
    if g <= 0 || g >= ONE {
        return lerp_rect(from, to, g);
    }
    let one = ONE as i64;
    let lead = (g as i64 * (2 * one - g as i64) / one) as i32;
    let trail = (g as i64 * g as i64 / one) as i32;
    let edge = |a: i32, b: i32, leads: bool| lerp(a, b, if leads { lead } else { trail });
    let (fr, tr) = (from.x as i64 + from.w as i64, to.x as i64 + to.w as i64);
    let (fb, tb) = (from.y as i64 + from.h as i64, to.y as i64 + to.h as i64);
    let x0 = edge(from.x, to.x, to.x < from.x);
    let y0 = edge(from.y, to.y, to.y < from.y);
    let x1 = edge(to_i32(fr), to_i32(tr), tr > fr);
    let y1 = edge(to_i32(fb), to_i32(tb), tb > fb);
    PxRect { x: x0, y: y0, w: x1.saturating_sub(x0).max(0), h: y1.saturating_sub(y0).max(0) }
}

/// `r` grown about its centre by `permille` per mille.
fn grow_rect(r: PxRect, permille: i32) -> PxRect {
    if permille == 0 {
        return r;
    }
    let (w, h) = (r.w as i64 * (1000 + permille as i64) / 1000, r.h as i64 * (1000 + permille as i64) / 1000);
    rect(r.x as i64 - (w - r.w as i64) / 2, r.y as i64 - (h - r.h as i64) / 2, w, h)
}

/// The Glow style's halo: layers of the same rounded rect, each a little larger and fainter at
/// the edge, together a soft falloff.
fn draw_halo(out: &mut Canvas, r: PxRect, radius: u16, colour: Rgb, a: u8) {
    const REACH: i64 = 10;
    let layer = (a as u32 * 28 / 255) as u8;
    if layer == 0 {
        return;
    }
    for k in (1..=REACH).rev() {
        out.fill_round_rect_alpha(rect(r.x as i64 - k, r.y as i64 - k, r.w as i64 + 2 * k, r.h as i64 + 2 * k), radius.saturating_add(k as u16), colour, layer);
    }
}

/// The selection mark over item rect `r` in `style`. `a` 0-255 is its opacity as set; `fade` its
/// fade on top of that (what a glass fill is faded by, since it has its own opacity); `sweep` the
/// Shine style's light band, as progress across the item.
fn draw_highlight(out: &mut Canvas, style: HighlightStyle, r: PxRect, hl: &Box_, a: u8, fade: u8, sweep: Option<i32>) {
    let edge = |x: i64, y: i64, w: i64, h: i64| rect(x, y, w.min(r.w as i64), h.min(r.h as i64));
    let radius = if style == HighlightStyle::Pill { pill_radius(r) } else { hl.radius };
    match style {
        HighlightStyle::Fill | HighlightStyle::Glow | HighlightStyle::Pill | HighlightStyle::Pop | HighlightStyle::Shine | HighlightStyle::Bounce => {
            if style == HighlightStyle::Glow {
                draw_halo(out, r, radius, hl.color, a);
            }
            match &hl.glass {
                Some(g) => draw_glass(out, r, radius, hl, g, fade),
                None => out.fill_round_rect_alpha(r, radius, hl.color, a),
            }
            if let Some(p) = sweep {
                draw_sweep(out, r, radius, p, fade);
            }
        }
        HighlightStyle::Outline => out.stroke_round_rect(r, hl.radius, 2, hl.color, a),
        HighlightStyle::Underline => {
            let bar = edge(r.x as i64, r.y as i64 + r.h as i64 - 3.min(r.h as i64), r.w as i64, 3);
            out.fill_round_rect_alpha(bar, hl.radius.min(1), hl.color, a)
        }
        HighlightStyle::Bar => out.fill_round_rect_alpha(edge(r.x as i64, r.y as i64, 4, r.h as i64), hl.radius.min(2), hl.color, a),
    }
}

/// The menu panel over the whole menu rect `menu`, clipped to it, faded by `a`; with `mask`, the
/// panel's corners as [`Frame::new`] worked them out.
fn draw_panel(out: &mut Canvas, menu: PxRect, p: &Box_, a: u8, mask: Option<&RoundMask>) {
    out.set_clip(Some(menu));
    if let Some(g) = &p.glass {
        draw_glass(out, menu, p.radius, p, g, a);
        out.set_clip(None);
        return;
    }
    let alpha = fade(opacity_to_alpha(p.opacity), a);
    match mask {
        Some(m) => out.fill_mask(m, p.color, alpha),
        None => out.fill_round_rect_alpha(menu, p.radius, p.color, alpha),
    }
    out.set_clip(None);
}

/// Panel (unless `panel_drawn`, as [`Frame::new`] drew it; with `mask` when it has the panel's
/// corners), highlight, icons and titles, all
/// clipped to the menu rect, as `motion` has them. Returns where the selected item's icon was
/// drawn, for the zoom exit.
fn draw_menu<'a>(out: &mut Canvas, theme: &Theme, assets: &'a Assets, view: &MenuView, panel_drawn: bool, mask: Option<&RoundMask>, motion: &Motion) -> Option<(PxRect, &'a Image)> {
    let m = &theme.menu;
    let menu = rect_px(&m.rect, out.width, out.height);
    if let Some(p) = m.panel.as_ref().filter(|_| !panel_drawn) {
        draw_panel(out, menu, p, motion.chrome(), mask);
    }
    let area = inset(menu, m.panel.as_ref().map_or(0, |p| p.padding));
    let count = view.entries.len();
    let placed = place(m, area, count, view.selected)?;
    out.set_clip(Some(menu));
    let first = placed.first;
    let selected = view.selected.min(count - 1);
    // Each shown item: its index, its rect as it stands (entrance offset applied), its opacity.
    let shown = || {
        (first..first + placed.visible).map(|i| {
            let e = motion.entrance(i - first);
            (i, shift(placed.rect(i), motion.offset(e)), alpha(e))
        })
    };

    // place scrolls so the selected item is always among the shown ones.
    let e = motion.entrance(selected - first);
    let mut hl = placed.rect(selected);
    let glide = if m.highlight_style == HighlightStyle::Bounce { motion.bounce(selected) } else { motion.glide(selected) };
    if let Some((from, g)) = glide {
        let from = placed.rect(from.min(count - 1));
        hl = if m.highlight_style == HighlightStyle::Pill { stretch_rect(from, hl, g) } else { lerp_rect(from, hl, g) };
    }
    let f = fade(alpha(e), alpha(motion.breathe()));
    let mut a = fade(fade(opacity_to_alpha(m.highlight.opacity), alpha(e)), alpha(motion.breathe()));
    let mut f = f;
    if matches!(view.focus, Focus::Button(i) if i < theme.buttons.len()) {
        // A button has the keyboard focus: Enter will not boot the entry, so it looks less chosen.
        (a, f) = (fade(a, 128), fade(f, 128));
    }
    draw_highlight(out, m.highlight_style, grow_rect(shift(hl, motion.offset(e)), motion.pop()), &m.highlight, a, f, motion.sweep());
    // The entry under the mouse pointer: the highlight, faint.
    if let Some(Hit::Entry(i)) = view.hover {
        if i != selected && (first..first + placed.visible).contains(&i) {
            let e = motion.entrance(i - first);
            let faint = (opacity_to_alpha(m.highlight.opacity) as u32 * 35 / 100) as u8;
            out.fill_round_rect_alpha(shift(placed.rect(i), motion.offset(e)), m.highlight.radius, m.highlight.color, fade(faint, alpha(e)));
        }
    }

    let icon_size = if m.show_icons { m.icon_size as i64 } else { 0 };
    let (_, text_h) = measure(assets, &m.font, m.size, "");
    let (text_h, gap) = (text_h as i64, m.size as i64 / 2);
    let mut chosen = None;
    for (i, r, a) in shown() {
        let image = view.entries[i]
            .icon
            .as_ref()
            .and_then(|class| theme.icons.get(class))
            .and_then(|file| assets.image(file));
        let Some(image) = image.filter(|_| icon_size > 0) else { continue };
        let c = inset(r, m.highlight.padding);
        let mut at = match m.layout {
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
        let scale = motion.icon_scale(i, selected);
        if scale != 100 {
            // Grown about its centre, and kept inside its item.
            let s = icon_size * scale as i64 / 100;
            at = rect(at.x as i64 - (s - icon_size) / 2, at.y as i64 - (s - icon_size) / 2, s, s);
            out.set_clip(Some(r.intersect(menu)));
        }
        draw_image_alpha(out, image, at, a);
        out.set_clip(Some(menu));
        if i == selected {
            chosen = Some((at, image));
        }
    }

    for (i, r, a) in shown() {
        if a == 0 {
            continue;
        }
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
        draw_text_alpha(out, assets, &m.font, m.size, &title, to_i32(x), to_i32(y), colour, a);
    }
    out.set_clip(None);
    chosen
}

/// Draws a title/countdown/hint text: its `y` is the top, its `x` the left edge, centre or right
/// edge as `align` says.
fn draw_element(out: &mut Canvas, assets: &Assets, el: &TextEl, text: &str, a: u8) {
    if a == 0 || text.is_empty() {
        return;
    }
    let (w, h) = (out.width, out.height);
    let x = resolve(&el.x, w) as i64;
    let y = resolve(&el.y, h);
    let tw = measure(assets, &el.font, el.size, text).0 as i64;
    let left = match el.align {
        Align::Left => x,
        Align::Center => x - tw / 2,
        Align::Right => x - tw,
    };
    draw_text_alpha(out, assets, &el.font, el.size, text, to_i32(left), y, el.color, a);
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

    /// [`heavy_live_frames_checksums`], taken before the per-frame panel was made cheap.
    const HEAVY_LIVE_CHECKSUMS: [u64; 6] =
        [0xdf25_7fca_6288_0148, 0x8b73_d83c_b35a_9a58, 0x7ce5_151a_a53d_5f4d, 0x03c5_33a1_f463_094a, 0xf4d7_a828_d618_2392, 0x4b25_053c_bb54_022c];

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
        frame.render(t, a, &MenuView { entries: e, selected, countdown, pose: None, clock: None, focus: Default::default(), hover: None, pointer: None }, &mut out);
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

    /// The rect of the selected item, as the renderer places it.
    fn selected_rect(t: &Theme, w: u32, h: u32, count: usize, selected: usize) -> PxRect {
        let m = rect_px(&t.menu.rect, w, h);
        let p = t.menu.panel.as_ref().map_or(0, |p| p.padding as i32);
        let area = PxRect { x: m.x + p, y: m.y + p, w: m.w - 2 * p, h: m.h - 2 * p };
        crate::layout::place(&t.menu, area, count, selected).unwrap().rect(selected)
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
        for layout in ["list", "row", "grid"] {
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
            frame.render(&t, &no_bg, &MenuView { entries: &e, selected: i % 4, countdown: Some(5), pose: None, clock: None, focus: Default::default(), hover: None, pointer: None }, &mut out);
            if i == 0 {
                first = Some(out.pixels.clone());
            }
        }
        frame.render(&t, &no_bg, &MenuView { entries: &e, selected: 0, countdown: Some(5), pose: None, clock: None, focus: Default::default(), hover: None, pointer: None }, &mut out);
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
            frame.render(other, &a, &MenuView { entries: &e, selected: 1, countdown: Some(5), pose: None, clock: None, focus: Default::default(), hover: None, pointer: None }, &mut out);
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
        for layout in ["list", "row", "grid"] {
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
        for layout in ["list", "row", "grid"] {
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

    #[allow(clippy::too_many_arguments)]
    fn draw_at(t: &Theme, a: &Assets, w: u32, h: u32, e: &[ViewEntry], selected: usize, pose: Option<Pose>, clock: Option<(u8, u8)>) -> Canvas {
        let frame = Frame::new(t, a, w, h);
        let mut out = Canvas::new(1, 1, Rgb(0, 0, 0));
        frame.render(t, a, &MenuView { entries: e, selected, countdown: Some(5), pose: pose.as_ref(), clock, focus: Default::default(), hover: None, pointer: None }, &mut out);
        out
    }

    fn pose(time_ms: u32, from: usize, since_select_ms: u32, exit_ms: Option<u32>) -> Option<Pose> {
        Some(Pose { time_ms, from, since_select_ms, exit_ms })
    }

    /// The basic theme on a plain background with `animation` and `edit` applied.
    fn animated(animation: serde_json::Value, edit: impl FnOnce(&mut serde_json::Value)) -> Theme {
        theme_with(|v| {
            v["background"]["image"] = serde_json::Value::Null;
            v["animation"] = animation;
            edit(v);
        })
    }

    #[test]
    fn pose_without_animations_is_the_still_screen() {
        let (_, a) = basic();
        let e = app_entries();
        let many: Vec<ViewEntry> = (0..14).map(|i| ViewEntry { title: alloc::format!("Entry {i}"), icon: Some("reboot".into()) }).collect();
        for layout in ["list", "row", "grid"] {
            let t = theme_with(|v| v["menu"]["layout"] = layout.into());
            for list in [&e[..], &many[..]] {
                let still = draw_at(&t, &a, 320, 180, list, 1, None, None);
                for p in [pose(0, 0, 0, None), pose(5, 3, 1, None), pose(99_999, 9, 50, Some(0)), pose(1, 1, 0, Some(99_999))] {
                    assert!(draw_at(&t, &a, 320, 180, list, 1, p, None).pixels == still.pixels, "{layout} {p:?}");
                }
            }
        }
        // The golden screen too.
        let (t, _) = basic();
        assert_eq!(checksum(&draw_at(&t, &a, 320, 180, &e, 1, pose(7, 2, 3, None), None)), BASIC_320X180_CHECKSUM);
    }

    #[test]
    fn entrance_fades_everything_in() {
        let (_, a) = basic();
        let e = app_entries();
        let t = animated(serde_json::json!({ "entrance": { "style": "fade", "duration_ms": 100, "stagger_ms": 100, "easing": "linear" } }), |_| {});
        let bare = theme_with(|v| {
            v["background"]["image"] = serde_json::Value::Null;
            v["menu"]["panel"] = serde_json::Value::Null;
            v["title"] = serde_json::Value::Null;
            v["countdown"] = serde_json::Value::Null;
            v["hint"] = serde_json::Value::Null;
        });
        let nothing = draw_at(&bare, &a, 320, 180, &[], 0, None, None);
        assert!(draw_at(&t, &a, 320, 180, &e, 1, pose(0, 1, 0, None), None).pixels == nothing.pixels, "nothing shows at first");
        let still = draw_at(&t, &a, 320, 180, &e, 1, None, None);
        // 3 items fit: the last one starts at 200 and is done at 300.
        let r = items(&t, 320, 180, 4, 1);
        assert_eq!(r.len(), 3);
        assert!(draw_at(&t, &a, 320, 180, &e, 1, pose(300, 1, 300, None), None).pixels == still.pixels);
        assert!(draw_at(&t, &a, 320, 180, &e, 1, pose(299, 1, 299, None), None).pixels != still.pixels);
        // At 100 the first item is in, the second starting, the third not yet.
        let mid = draw_at(&t, &a, 320, 180, &e, 1, pose(100, 1, 100, None), None);
        let region = |c: &Canvas, r: PxRect| (r.y..r.y + r.h).flat_map(|y| (r.x..r.x + r.w).map(move |x| (x, y))).map(|(x, y)| c.get(x as u32, y as u32)).collect::<Vec<_>>();
        assert_eq!(region(&mid, r[0]), region(&still, r[0]));
        assert_ne!(region(&mid, r[1]), region(&still, r[1]));
        let panel_only = theme_with(|v| {
            v["background"]["image"] = serde_json::Value::Null;
            v["title"] = serde_json::Value::Null;
            v["countdown"] = serde_json::Value::Null;
            v["hint"] = serde_json::Value::Null;
        });
        assert_eq!(region(&mid, r[2]), region(&draw_at(&panel_only, &a, 320, 180, &[], 0, None, None), r[2]));
    }

    /// The right and top edges of everything drawn over `base`.
    fn top_right(c: &Canvas, base: &Canvas) -> (u32, u32) {
        let d = diff(c, base);
        (d.iter().map(|p| p.0).max().unwrap(), d.iter().map(|p| p.1).min().unwrap())
    }

    #[test]
    fn rise_and_slide_move_items() {
        let (_, a) = basic();
        let one = entries(&[("Only", Some("reboot"))]);
        for (style, dx, dy) in [("rise", 0, 5), ("slide", -5, 0)] {
            let t = animated(serde_json::json!({ "entrance": { "style": style, "duration_ms": 1000, "distance": 10, "easing": "linear" } }), |v| {
                v["menu"]["panel"] = serde_json::Value::Null;
                v["title"] = serde_json::Value::Null;
                v["countdown"] = serde_json::Value::Null;
                v["hint"] = serde_json::Value::Null;
            });
            let base = draw_at(&t, &a, 320, 180, &[], 0, None, None);
            let (x0, y0) = top_right(&draw_at(&t, &a, 320, 180, &one, 0, None, None), &base);
            let (x1, y1) = top_right(&draw_at(&t, &a, 320, 180, &one, 0, pose(500, 0, 500, None), None), &base);
            assert_eq!((x1 as i32 - x0 as i32, y1 as i32 - y0 as i32), (dx, dy), "{style}");
        }
    }

    #[test]
    fn highlight_glides() {
        let (_, a) = basic();
        let e = app_entries();
        let t = animated(serde_json::json!({ "highlight": { "duration_ms": 100, "easing": "linear" } }), |_| {});
        let r = items(&t, 320, 180, 4, 1);
        let x = (r[0].x + r[0].w - 8) as u32;
        let lit = |c: &Canvas, y: i32| c.get(x, y as u32).0 > 0xc0;
        // At the start the highlight is still on item 0, half way it is between, at the end on 1.
        let start = draw_at(&t, &a, 320, 180, &e, 1, pose(1000, 0, 0, None), None);
        assert!(lit(&start, r[0].y + 2) && !lit(&start, r[1].y + r[1].h - 2));
        let half = draw_at(&t, &a, 320, 180, &e, 1, pose(1000, 0, 50, None), None);
        let step = r[1].y - r[0].y;
        assert!(!lit(&half, r[0].y + 2) && lit(&half, r[0].y + step / 2 + 2) && lit(&half, r[1].y + 4) && !lit(&half, r[1].y + r[1].h - 2));
        let end = draw_at(&t, &a, 320, 180, &e, 1, pose(1000, 0, 100, None), None);
        assert!(end.pixels == draw_at(&t, &a, 320, 180, &e, 1, None, None).pixels);
    }

    #[test]
    fn glide_follows_scrolling_and_grid() {
        let (_, a) = basic();
        let many: Vec<ViewEntry> = (0..14).map(|i| ViewEntry { title: alloc::format!("E{i}"), icon: None }).collect();
        for layout in ["list", "grid"] {
            let t = animated(serde_json::json!({ "highlight": { "duration_ms": 100 } }), |v| {
                v["menu"]["layout"] = layout.into();
                v["menu"]["columns"] = 3.into();
                v["menu"]["item_height"] = 30.into();
            });
            // Select the last entry, scrolled to; the glide starts on the previous entry where it
            // now is (in the grid: one column to the left in the same row).
            let sel = 13;
            let (rects, first) = {
                let m = rect_px(&t.menu.rect, 320, 180);
                let p = t.menu.panel.as_ref().map_or(0, |p| p.padding as i32);
                menu_items(&t.menu, PxRect { x: m.x + p, y: m.y + p, w: m.w - 2 * p, h: m.h - 2 * p }, 14, sel)
            };
            assert!(first > 0, "{layout} scrolls");
            let start = draw_at(&t, &a, 320, 180, &many, sel, pose(1000, 12, 0, None), None);
            let end = draw_at(&t, &a, 320, 180, &many, sel, pose(1000, 12, 100, None), None);
            // Pixels near the right edge of an item, where no text is: lit by the highlight or not.
            let lit = |c: &Canvas, r: PxRect| c.get((r.x + r.w - 5) as u32, (r.y + r.h / 2) as u32).0 > 0xc0;
            let (prev, now) = (rects[12 - first], rects[sel - first]);
            assert!(lit(&start, prev) && !lit(&start, now), "{layout}");
            assert!(!lit(&end, prev) && lit(&end, now), "{layout}");
        }
    }

    #[test]
    fn selected_icon_grows_inside_its_item() {
        let (_, a) = basic();
        let e = app_entries();
        for layout in ["list", "row", "grid"] {
            let small = animated(serde_json::json!({}), |v| v["menu"]["layout"] = layout.into());
            let big = animated(serde_json::json!({ "selected": { "icon_scale": 200, "duration_ms": 100, "easing": "linear" } }), |v| {
                v["menu"]["layout"] = layout.into();
                v["menu"]["item_height"] = 40.into();
                v["menu"]["rect"]["h"] = serde_json::json!({ "pct": 80.0, "px": 0 });
            });
            let small = theme_with(|v| {
                *v = serde_json::to_value(&small).unwrap();
                v["menu"]["item_height"] = 40.into();
                v["menu"]["rect"]["h"] = serde_json::json!({ "pct": 80.0, "px": 0 });
            });
            let r = selected_rect(&big, 320, 180, 4, 3);
            let before = draw_at(&small, &a, 320, 180, &e, 3, None, None);
            let after = draw_at(&big, &a, 320, 180, &e, 3, None, None);
            let d = diff(&before, &after);
            assert!(!d.is_empty(), "{layout}");
            assert!(d.iter().all(|&(x, y)| inside(r, x, y)), "{layout}: {:?}", d.iter().find(|&&(x, y)| !inside(r, x, y)));
            // Half way the icon is between, and the item selected before shrinks back.
            let half = draw_at(&big, &a, 320, 180, &e, 3, pose(500, 2, 50, None), None);
            assert!(half.pixels != after.pixels && half.pixels != before.pixels);
            assert!(draw_at(&big, &a, 320, 180, &e, 3, pose(500, 2, 0, None), None).pixels != before.pixels, "item 2 starts big");
        }
    }

    #[test]
    fn idle_breathes_the_highlight() {
        let (_, a) = basic();
        let e = app_entries();
        let t = animated(serde_json::json!({ "idle": { "style": "breathe", "period_ms": 1000, "amount": 50 } }), |v| v["background"]["dim"] = 0.into());
        let r = items(&t, 320, 180, 4, 0)[0];
        let (x, y) = ((r.x + r.w - 8) as u32, (r.y + r.h / 2) as u32);
        let full = draw_at(&t, &a, 320, 180, &e, 0, pose(0, 0, 0, None), None);
        assert!(full.pixels == draw_at(&t, &a, 320, 180, &e, 0, None, None).pixels);
        let low = draw_at(&t, &a, 320, 180, &e, 0, pose(500, 0, 500, None), None);
        assert!(low.get(x, y).0 + 40 < full.get(x, y).0, "{:?} vs {:?}", low.get(x, y), full.get(x, y));
        assert!(draw_at(&t, &a, 320, 180, &e, 0, pose(1000, 0, 1000, None), None).pixels == full.pixels);
    }

    #[test]
    fn exit_ends_black() {
        let (t0, a) = basic();
        let e = app_entries();
        for style in ["fade", "zoom"] {
            let t = theme_with(|v| v["animation"] = serde_json::json!({ "exit": { "style": style, "duration_ms": 100, "easing": "linear" } }));
            let still = draw_at(&t0, &a, 320, 180, &e, 3, None, None);
            assert!(draw_at(&t, &a, 320, 180, &e, 3, pose(9000, 3, 9000, Some(0)), None).pixels == still.pixels, "{style}");
            let end = draw_at(&t, &a, 320, 180, &e, 3, pose(9000, 3, 9000, Some(100)), None);
            assert!(end.pixels.iter().all(|&p| p == 0), "{style}");
            let mid = draw_at(&t, &a, 320, 180, &e, 3, pose(9000, 3, 9000, Some(50)), None);
            let lum = |c: &Canvas| c.pixels.iter().map(|&p| (p & 0xff) as u64).sum::<u64>();
            assert!(lum(&mid) < lum(&still) && lum(&mid) > 0, "{style}");
        }
        // Zoom: the chosen icon is drawn grown over the darkened screen, beyond its item.
        let fade = theme_with(|v| v["animation"] = serde_json::json!({ "exit": { "style": "fade", "duration_ms": 100, "easing": "linear" } }));
        let zoom = theme_with(|v| v["animation"] = serde_json::json!({ "exit": { "style": "zoom", "duration_ms": 100, "easing": "linear" } }));
        let p = pose(9000, 3, 9000, Some(40));
        let d = diff(&draw_at(&fade, &a, 320, 180, &e, 3, p, None), &draw_at(&zoom, &a, 320, 180, &e, 3, p, None));
        let r = selected_rect(&zoom, 320, 180, 4, 3);
        assert!(d.iter().any(|&(x, y)| !inside(r, x, y)), "grown past the item");
    }

    #[test]
    fn highlight_styles() {
        let (_, a) = basic();
        let e = entries(&[("A", None), ("B", None)]);
        let lit = Rgb(0xff, 0, 0);
        let styled = |style: &str| {
            let t = animated(serde_json::json!({}), |v| {
                v["menu"]["highlight_style"] = style.into();
                v["menu"]["highlight"] = serde_json::json!({ "color": "#ff0000", "opacity": 100, "radius": 0, "padding": 4 });
                v["menu"]["panel"] = serde_json::Value::Null;
            });
            (draw_at(&t, &a, 320, 180, &e, 0, None, None), items(&t, 320, 180, 2, 0)[0])
        };
        let (c, r) = styled("fill");
        let (right, bottom, mid_y) = ((r.x + r.w - 1) as u32, (r.y + r.h - 1) as u32, (r.y + r.h / 2) as u32);
        let (x, y) = (r.x as u32, r.y as u32);
        assert!([(x, y), (right, bottom), (right - 8, mid_y)].iter().all(|&(px, py)| c.get(px, py) == lit));
        let (c, _) = styled("outline");
        assert!([(x, y), (x + 1, y + 1), (right, bottom), (right - 1, mid_y), (right - 8, y + 1)].iter().all(|&(px, py)| c.get(px, py) == lit));
        assert!([(x + 2, mid_y), (right - 8, mid_y), (right - 2, mid_y)].iter().all(|&(px, py)| c.get(px, py) != lit));
        let (c, _) = styled("underline");
        assert!((0..3).all(|d| c.get(right - 8, bottom - d) == lit) && c.get(right - 8, bottom - 3) != lit && c.get(x, y) != lit);
        let (c, _) = styled("bar");
        assert!((0..4).all(|d| c.get(x + d, mid_y) == lit) && c.get(x + 4, mid_y) != lit && c.get(right, mid_y) != lit);
    }

    /// The basic theme without a background image, with `style` marking the selection and slow
    /// 200 ms glide and selection animations.
    fn styled_theme(style: &str) -> Theme {
        animated(serde_json::json!({ "highlight": { "duration_ms": 200, "easing": "linear" }, "selected": { "icon_scale": 100, "duration_ms": 200, "easing": "linear" } }), |v| {
            v["menu"]["highlight_style"] = style.into();
            v["menu"]["highlight"] = serde_json::json!({ "color": "#ff0000", "opacity": 100, "radius": 4, "padding": 4 });
        })
    }

    #[test]
    fn new_styles_differ_from_fill_while_animating_and_settle() {
        let (_, a) = basic();
        let e = app_entries();
        let fill = styled_theme("fill");
        let at = |t: &Theme, since: u32| draw_at(t, &a, 320, 180, &e, 1, pose(5000, 0, since, None), None);
        let settled = draw_at(&fill, &a, 320, 180, &e, 1, None, None);
        assert!(at(&fill, 100).pixels != settled.pixels, "fill glides");
        for style in ["glow", "pill", "pop", "shine", "bounce"] {
            let t = styled_theme(style);
            for since in [60u32, 100, 140] {
                assert!(at(&t, since).pixels != at(&fill, since).pixels, "{style} at {since} ms");
            }
            // After the animations the screen is the still one, the same at any later time.
            let end = draw_at(&t, &a, 320, 180, &e, 1, pose(5000, 0, 100_000, None), None);
            let still = draw_at(&t, &a, 320, 180, &e, 1, None, None);
            assert!(end.pixels == still.pixels, "{style} settled equals the still screen");
            assert!(end.pixels == draw_at(&t, &a, 320, 180, &e, 1, pose(9000, 0, 200_000, None), None).pixels, "{style} stable");
        }
    }

    #[test]
    fn pill_is_round_and_stretches_between_items() {
        let (_, a) = basic();
        let e = app_entries();
        let t = styled_theme("pill");
        let r = items(&t, 320, 180, 4, 1);
        let mid = draw_at(&t, &a, 320, 180, &e, 1, pose(5000, 0, 100, None), None);
        // Half way the pill covers both the end of item 0 and the start of item 1 (stretched).
        let x = (r[0].x + r[0].w / 2) as u32;
        let lit = |y: i32| mid.get(x, y as u32).0 > 0xc0;
        assert!(lit(r[0].y + r[0].h - 3) && lit(r[1].y + 3), "stretched over the gap");
        // Settled, its corners are round: the item's corner pixel is not lit, its middle is.
        let end = draw_at(&t, &a, 320, 180, &e, 1, None, None);
        assert!(end.get(r[1].x as u32, r[1].y as u32).0 < 0xc0 && end.get((r[1].x + 20) as u32, (r[1].y + r[1].h / 2) as u32).0 > 0xc0);
    }

    #[test]
    fn bounce_overshoots_the_target() {
        let (_, a) = basic();
        let e = app_entries();
        let t = styled_theme("bounce");
        let r = items(&t, 320, 180, 4, 1);
        let x = (r[1].x + r[1].w / 2) as u32;
        let lit = |c: &Canvas, y: i32| c.get(x, y as u32).0 > 0xc0;
        // Out-back runs past the end: somewhere in the glide the highlight reaches below item 1.
        let past = (10..200).step_by(10).any(|since| {
            let c = draw_at(&t, &a, 320, 180, &e, 1, pose(5000, 0, since, None), None);
            lit(&c, r[1].y + r[1].h + 1)
        });
        assert!(past, "overshoots");
    }

    #[test]
    fn pop_grows_the_selected_highlight_then_settles() {
        let (_, a) = basic();
        let e = app_entries();
        let t = styled_theme("pop");
        let r = items(&t, 320, 180, 4, 0);
        let c = draw_at(&t, &a, 320, 180, &e, 0, pose(5000, 0, 100, None), None);
        let still = draw_at(&t, &a, 320, 180, &e, 0, None, None);
        let d = diff(&c, &still);
        assert!(!d.is_empty() && d.iter().any(|&(x, y)| !inside(r[0], x, y)), "grown past the item");
        assert!(draw_at(&t, &a, 320, 180, &e, 0, pose(5000, 0, 200, None), None).pixels == still.pixels);
    }

    #[test]
    fn shine_sweeps_once() {
        let (_, a) = basic();
        let e = app_entries();
        let t = styled_theme("shine");
        let still = draw_at(&t, &a, 320, 180, &e, 0, None, None);
        let mut seen = 0;
        for since in (0..SWEEP_MS).step_by(65) {
            seen += (draw_at(&t, &a, 320, 180, &e, 0, pose(5000, 0, since, None), None).pixels != still.pixels) as u32;
        }
        assert!(seen >= 7, "light on most steps, {seen}");
        assert!(draw_at(&t, &a, 320, 180, &e, 0, pose(5000, 0, SWEEP_MS, None), None).pixels == still.pixels);
    }

    #[test]
    fn glass_panel_blurs_only_the_menu_and_is_baked() {
        let (plain, a) = basic();
        let e = app_entries();
        let glassy = theme_with(|v| {
            v["menu"]["panel"]["glass"] = serde_json::json!({ "blur": 24, "tint": "#ffffff", "tint_opacity": 12, "shine": 60, "border": "#ffffff", "border_opacity": 40 });
        });
        let (w, h) = (320, 180);
        let (flat, glass) = (draw(&plain, &a, w, h, &e, 0, None), draw(&glassy, &a, w, h, &e, 0, None));
        let menu = rect_px(&glassy.menu.rect, w, h);
        let d = diff(&flat, &glass);
        assert!(!d.is_empty() && d.iter().all(|&(x, y)| inside(menu, x, y)), "only the menu rect differs");
        // The baked panel and a panel drawn each frame (fading in) agree once the fade is full.
        let animated = theme_with(|v| {
            v["menu"]["panel"]["glass"] = serde_json::json!({ "blur": 24, "tint": "#ffffff", "tint_opacity": 12, "shine": 60, "border": "#ffffff", "border_opacity": 40 });
            v["animation"] = serde_json::json!({ "entrance": { "style": "fade", "duration_ms": 100, "stagger_ms": 0, "easing": "linear" } });
        });
        let still = draw_at(&animated, &a, w, h, &e, 0, None, None);
        let done = draw_at(&animated, &a, w, h, &e, 0, pose(5000, 0, 5000, None), None);
        assert!(still.pixels == done.pixels);
    }

    #[test]
    fn glass_highlight_draws_over_the_panel() {
        let (_, a) = basic();
        let e = app_entries();
        let t = styled_theme("fill");
        let g = theme_with(|v| {
            v["background"]["image"] = serde_json::Value::Null;
            v["menu"]["highlight"]["glass"] = serde_json::json!({ "blur": 10, "tint": "#ffffff", "tint_opacity": 20, "shine": 80, "border": "#ffffff", "border_opacity": 60 });
        });
        let (p, q) = (draw_at(&t, &a, 320, 180, &e, 0, None, None), draw_at(&g, &a, 320, 180, &e, 0, None, None));
        assert!(!diff(&p, &q).is_empty());
    }

    #[test]
    fn grid_stays_in_menu() {
        let (_, a) = basic();
        let many: Vec<ViewEntry> = (0..40).map(|i| ViewEntry { title: alloc::format!("{i}"), icon: Some("reboot".into()) }).collect();
        for columns in [1, 3, 16] {
            let t = theme_with(|v| {
                v["menu"]["layout"] = "grid".into();
                v["menu"]["columns"] = columns.into();
                v["menu"]["item_height"] = 40.into();
            });
            let m = rect_px(&t.menu.rect, 320, 180);
            let empty = draw(&t, &a, 320, 180, &[], 0, None);
            let mut seen = Vec::new();
            for selected in [0, 5, 17, 39, 99] {
                let c = draw(&t, &a, 320, 180, &many, selected, None);
                let d = diff(&empty, &c);
                assert!(!d.is_empty() && d.iter().all(|&(x, y)| inside(m, x, y)), "columns {columns} selected {selected}");
                seen.push(c.pixels);
            }
            assert!(seen[0] != seen[3], "columns {columns}: scrolled");
        }
    }

    #[test]
    fn time_in_texts() {
        let (_, a) = basic();
        let e = app_entries();
        let with = |title: &str, hint: &str| {
            theme_with(|v| {
                v["title"]["text"] = title.into();
                v["hint"]["text"] = hint.into();
                v["countdown"]["text"] = alloc::format!("{hint} %d").into();
            })
        };
        let clocked = with("It is {time}", "{time}{time}");
        let plain = with("It is 09:05", "09:0509:05");
        assert!(draw_at(&clocked, &a, 320, 180, &e, 0, None, Some((9, 5))).pixels == draw_at(&plain, &a, 320, 180, &e, 0, None, None).pixels);
        let empty = with("It is ", "");
        assert!(draw_at(&clocked, &a, 320, 180, &e, 0, None, None).pixels == draw_at(&empty, &a, 320, 180, &e, 0, None, None).pixels);
    }

    #[test]
    fn effect_background_draws_the_panel_each_frame() {
        let (_, a) = basic();
        let e = app_entries();
        // An opaque panel over the whole screen hides the effect, so the screen with it (panel
        // drawn every frame) must equal the one without (panel baked into the frame).
        let themed = |effect: bool| {
            theme_with(|v| {
                let full = serde_json::json!({ "x": {"pct": 0.0, "px": 0}, "y": {"pct": 0.0, "px": 0},
                    "w": {"pct": 100.0, "px": 0}, "h": {"pct": 100.0, "px": 0} });
                v["menu"]["rect"] = full;
                v["menu"]["panel"] = serde_json::json!({ "color": "#203040", "opacity": 100, "radius": 0, "padding": 4 });
                if effect {
                    v["background"]["effect"] = serde_json::json!({ "kind": "starfield", "density": 100 });
                }
            })
        };
        let still = draw_at(&themed(false), &a, 320, 180, &e, 1, None, None);
        assert!(draw_at(&themed(true), &a, 320, 180, &e, 1, pose(1234, 1, 0, None), None).pixels == still.pixels);
    }

    /// The heavy VM scenarios' theme (menu over 80 % x 85 % of the screen, panel radius 300, the
    /// starfield theme's entrance and breathe) with `effect` as the live background.
    fn heavy_live(effect: &str) -> Theme {
        theme_with(|v| {
            v["menu"]["rect"] = serde_json::json!({ "x": {"pct": 10.0, "px": 0}, "y": {"pct": 10.0, "px": 0},
                                                    "w": {"pct": 80.0, "px": 0}, "h": {"pct": 85.0, "px": 0} });
            v["menu"]["panel"]["radius"] = 300.into();
            v["background"]["effect"] = serde_json::json!({ "kind": effect, "speed": 100, "density": 60 });
            v["animation"] = serde_json::json!({
                "entrance": { "style": "fade", "duration_ms": 400 },
                "idle": { "style": "breathe", "period_ms": 2000, "amount": 30 },
            });
        })
    }

    /// Frames drawn every frame over a live background (panel, fades) keep their exact pixels.
    #[test]
    fn heavy_live_frames_checksums() {
        let (_, a) = basic();
        let e = app_entries();
        let mut sums = Vec::new();
        for effect in ["starfield", "matrix"] {
            let t = heavy_live(effect);
            for p in [pose(120, 0, 120, None), pose(5_000, 0, 5_000, None), pose(9_000, 2, 30, Some(100))] {
                sums.push(checksum(&draw_at(&t, &a, 1280, 800, &e, 1, p, Some((7, 5)))));
            }
        }
        assert_eq!(sums, HEAVY_LIVE_CHECKSUMS, "{sums:#018x?}");
    }

    /// Render time of the heavy live themes at 1280x800, as the VM's heavy scenarios draw them:
    /// `cargo test --release -p nova-render heavy_live_timings -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn heavy_live_timings() {
        let (_, a) = basic();
        let e = app_entries();
        for effect in ["starfield", "matrix", "gradient", "snow"] {
            let t = heavy_live(effect);
            let frame = Frame::new(&t, &a, 1280, 800);
            let mut out = Canvas::new(0, 0, Rgb(0, 0, 0));
            let frames = 60;
            let start = std::time::Instant::now();
            for i in 0..frames {
                let p = Pose { time_ms: 10_000 + i * 33, from: 1, since_select_ms: 10_000, exit_ms: None };
                frame.render(&t, &a, &MenuView { entries: &e, selected: 1, countdown: Some(5), pose: Some(&p), clock: Some((7, 5)), focus: Default::default(), hover: None, pointer: None }, &mut out);
            }
            println!("heavy {effect}: {:.2} ms per frame", start.elapsed().as_secs_f64() * 1000.0 / frames as f64);
        }
        // The heavy panel alone (1024x680, radius 300, half transparent): corners worked out on
        // every draw, as every frame did before, against the mask worked out once.
        let mut c = Canvas::new(1280, 800, Rgb(40, 50, 60));
        let r = PxRect { x: 128, y: 80, w: 1024, h: 680 };
        let time = |c: &mut Canvas, f: &dyn Fn(&mut Canvas)| {
            let start = std::time::Instant::now();
            for _ in 0..60 {
                f(c);
            }
            start.elapsed().as_secs_f64() * 1000.0 / 60.0
        };
        let fresh = time(&mut c, &|c| c.fill_mask(&RoundMask::new(c, r, 300), Rgb(0, 0, 0), 128));
        let mask = RoundMask::with_alpha(&c, r, 300, 128);
        let kept = time(&mut c, &|c| c.fill_mask(&mask, Rgb(0, 0, 0), 128));
        println!("heavy panel: {fresh:.2} ms with its corners worked out, {kept:.2} ms with the mask");
    }

    /// The Glass preset's panel, highlight and four glass buttons over a changing background.
    fn glass_bench_theme(glass: bool) -> Theme {
        theme_with(|v| {
            v["background"]["image"] = serde_json::Value::Null;
            v["background"]["effect"] = serde_json::json!({ "kind": "gradient", "speed": 100, "density": 60 });
            v["menu"]["rect"] = serde_json::json!({ "x": {"pct": 28.0, "px": 0}, "y": {"pct": 30.0, "px": 0}, "w": {"pct": 44.0, "px": 0}, "h": {"pct": 46.0, "px": 0} });
            v["menu"]["highlight_style"] = "pill".into();
            v["menu"]["highlight"]["padding"] = 14.into();
            v["menu"]["panel"]["radius"] = 30.into();
            v["menu"]["item_height"] = 54.into();
            v["menu"]["size"] = 24.into();
            v["animation"] = serde_json::json!({ "highlight": { "duration_ms": 320, "easing": "ease-out-quint" } });
            let rect = |x: f64| serde_json::json!({ "x": {"pct": x, "px": 0}, "y": {"pct": 4.0, "px": 0}, "w": {"pct": 0.0, "px": 160}, "h": {"pct": 0.0, "px": 64} });
            let mut b = serde_json::json!({ "color": "#ffffff", "opacity": 12, "radius": 20, "padding": 6 });
            if glass {
                v["menu"]["panel"]["glass"] = serde_json::json!({ "blur": 28, "tint": "#dbe6ff", "tint_opacity": 14, "shine": 35, "border": "#ffffff", "border_opacity": 38 });
                v["menu"]["highlight"]["glass"] = serde_json::json!({ "blur": 6, "tint": "#ffffff", "tint_opacity": 10, "shine": 45, "border": "#ffffff", "border_opacity": 50 });
                b["glass"] = serde_json::json!({ "blur": 10, "tint": "#ffffff", "tint_opacity": 10, "shine": 40, "border": "#ffffff", "border_opacity": 40 });
            }
            let button = |x: f64| serde_json::json!({
                "rect": rect(x), "image": null, "text": "Power", "font": "DejaVu Sans", "size": 18, "color": "#ffffff",
                "box": b, "focus_color": "#ffffff", "focus_box": b, "action": { "kind": "poweroff" } });
            v["buttons"] = serde_json::json!([button(5.0), button(25.0), button(45.0), button(65.0)]);
        })
    }

    /// Glass over a moving background at 1080p and 4K, one core:
    /// `cargo test --release -p nova-render glass_timings -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn glass_timings() {
        let (_, a) = basic();
        let e = app_entries();
        for (w, h) in [(1920u32, 1080u32), (3840, 2160)] {
            let mut per = [0.0f64; 2];
            for (k, glass) in [false, true].into_iter().enumerate() {
                let t = glass_bench_theme(glass);
                let (_, problems) = Assets::load(&t, &read);
                assert_eq!(problems, []);
                let frame = Frame::new(&t, &a, w, h);
                let mut out = Canvas::new(0, 0, Rgb(0, 0, 0));
                let frames = 20;
                let mut run = |n: u32| {
                    let start = std::time::Instant::now();
                    for i in 0..n {
                        let p = Pose { time_ms: 10_000 + i * 33, from: 1, since_select_ms: 100 + (i % 10) * 20, exit_ms: None };
                        frame.render(&t, &a, &MenuView { entries: &e, selected: 2, countdown: Some(5), pose: Some(&p), clock: Some((7, 5)), focus: Default::default(), hover: None, pointer: None }, &mut out);
                    }
                    start.elapsed().as_secs_f64() * 1000.0 / n as f64
                };
                run(3);
                per[k] = run(frames);
            }
            println!("glass {w}x{h}: {:.2} ms per frame with glass, {:.2} ms without, glass costs {:.2} ms", per[1], per[0], per[1] - per[0]);
        }
    }

    /// Up and Down move a whole row of the grid as drawn: fewer columns in a narrow menu.
    #[test]
    fn menu_columns_as_laid_out() {
        let grid = |columns: u8, width_px: i32| {
            theme_with(|v| {
                v["menu"]["layout"] = "grid".into();
                v["menu"]["columns"] = columns.into();
                v["menu"]["item_height"] = 40.into();
                v["menu"]["rect"]["w"] = serde_json::json!({ "pct": 0.0, "px": width_px });
            })
        };
        // Panel padding 6 each side; items 40 + spacing 4.
        assert_eq!(menu_columns(&grid(4, 500), 1280, 800, 9), 4);
        assert_eq!(menu_columns(&grid(4, 12 + 40 * 2 + 4), 1280, 800, 9), 2, "two fit");
        assert_eq!(menu_columns(&grid(4, 500), 1280, 800, 3), 3, "fewer entries than columns");
        assert_eq!(menu_columns(&grid(4, 500), 1280, 800, 0), 1);
        assert_eq!(menu_columns(&grid(4, 0), 1280, 800, 9), 1, "nothing shown");
        for layout in ["list", "row"] {
            let t = theme_with(|v| v["menu"]["layout"] = layout.into());
            assert_eq!(menu_columns(&t, 1280, 800, 9), 1, "{layout}");
        }
    }

    #[test]
    fn faded_image() {
        let (_, a) = basic();
        let img = a.image("reboot.png").unwrap();
        let at = PxRect { x: 3, y: 4, w: 30, h: 20 };
        let mut one = Canvas::new(40, 30, Rgb(9, 9, 9));
        let mut two = one.clone();
        let blank = one.clone();
        crate::assets::draw_image(&mut one, img, at);
        draw_image_alpha(&mut two, img, at, 255);
        assert!(one.pixels == two.pixels);
        let mut none = blank.clone();
        draw_image_alpha(&mut none, img, at, 0);
        assert!(none.pixels == blank.pixels);
        let mut half = blank.clone();
        draw_image_alpha(&mut half, img, at, 128);
        assert!(half.pixels != blank.pixels && half.pixels != one.pixels);
    }
}
