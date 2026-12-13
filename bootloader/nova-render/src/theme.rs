//! Theme file format (`theme.json`) and its validation.
//!
//! Lengths are `pct% of the axis + px`, colours are `"#rrggbb"`. Unknown fields are ignored so
//! newer themes still load on older bootloaders.

use crate::motion::*;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde::de::{self, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

pub const ICON_CLASSES: [&str; 7] = ["windows", "cachyos", "arch", "linux", "grub", "firmware", "reboot"];
pub const MAX_FONTS: usize = 8;
pub const MIN_TEXT: u16 = 8;
pub const MAX_TEXT: u16 = 200;
pub const MAX_IMAGE_W: u32 = 3840;
pub const MAX_IMAGE_H: u32 = 2160;
pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_FONT_BYTES: usize = 20 * 1024 * 1024;
/// Largest theme.json read, by the bootloader and the theme builder.
pub const MAX_THEME_BYTES: usize = 1024 * 1024;

/// `pct`% of the axis length plus `px` pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Len {
    pub pct: f32,
    pub px: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: Len,
    pub y: Len,
    pub w: Len,
    pub h: Len,
}

/// Serialised as `"#rrggbb"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    fn parse(s: &str) -> Option<Rgb> {
        let h = s.strip_prefix('#')?;
        if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(h, 16).ok()?;
        Some(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2))
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgb::parse(&s).ok_or_else(|| de::Error::custom(format!("expected a colour like \"#rrggbb\", got \"{s}\"")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    Fill,
    Fit,
    Stretch,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MenuLayout {
    List,
    Row,
    /// Rows of `columns` items, icon above title.
    Grid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Background {
    pub image: Option<String>,
    pub fit: Fit,
    pub color: Rgb,
    /// 0-100
    pub dim: u8,
    /// A procedural live background.
    #[serde(default)]
    pub effect: Option<Effect>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FontRef {
    pub file: String,
    pub family: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename = "Box")]
pub struct Box_ {
    pub color: Rgb,
    /// 0-100
    pub opacity: u8,
    pub radius: u16,
    pub padding: u16,
    /// Frosted glass look; `None` is a plain fill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glass: Option<Glass>,
}

/// Frosted glass, usable on the panel, the highlight and buttons.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Glass {
    /// Blur radius of what is behind, 0-64 px (0 = no blur).
    #[serde(default)]
    pub blur: u8,
    /// Colour laid over the blur, at `tint_opacity` 0-100.
    pub tint: Rgb,
    #[serde(default)]
    pub tint_opacity: u8,
    /// Strength 0-100 of the light shine along the top edge.
    #[serde(default)]
    pub shine: u8,
    /// Thin border colour, at `border_opacity` 0-100 (0 = none).
    pub border: Rgb,
    #[serde(default)]
    pub border_opacity: u8,
}

pub const MAX_BLUR: u8 = 64;
/// The mouse pointer's size range in pixels.
pub const MIN_POINTER: u16 = 8;
pub const MAX_POINTER: u16 = 96;
pub const MAX_BUTTONS: usize = 16;
pub const MAX_LABELS: usize = 16;

/// What a button does when pressed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ButtonAction {
    Poweroff,
    Restart,
    /// Restart into the firmware (BIOS) settings.
    Firmware,
    /// Start the menu entry whose title is `title`.
    Boot { title: String },
    /// Switch theme: `next` cycles the themes on the drive, else opens the theme list.
    Theme {
        #[serde(default)]
        next: bool,
    },
}

/// A clickable button: an image, a text, or both (image left of text).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub rect: Rect,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    pub font: String,
    pub size: u16,
    pub color: Rgb,
    /// Background box; its `glass` gives the glass look.
    pub r#box: Box_,
    /// Text colour and box while hovered or focused.
    pub focus_color: Rgb,
    pub focus_box: Box_,
    pub action: ButtonAction,
}

/// Text and/or a picture placed anywhere; never clickable. Text may hold `{time}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub rect: Rect,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    pub font: String,
    pub size: u16,
    pub color: Rgb,
    pub align: Align,
    #[serde(default)]
    pub r#box: Option<Box_>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PointerStyle {
    #[default]
    Arrow,
    Dot,
    Ring,
}

/// The mouse pointer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pointer {
    pub enabled: bool,
    #[serde(default)]
    pub style: PointerStyle,
    pub color: Rgb,
    /// 8-96 px.
    pub size: u16,
    /// An image used instead of `style`.
    #[serde(default)]
    pub image: Option<String>,
}

impl Default for Pointer {
    fn default() -> Pointer {
        Pointer { enabled: true, style: PointerStyle::Arrow, color: Rgb(255, 255, 255), size: 24, image: None }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Menu {
    pub rect: Rect,
    pub layout: MenuLayout,
    pub item_height: u16,
    pub spacing: u16,
    pub font: String,
    pub size: u16,
    pub color: Rgb,
    pub selected_color: Rgb,
    pub highlight: Box_,
    pub panel: Option<Box_>,
    pub icon_size: u16,
    pub show_icons: bool,
    #[serde(default)]
    pub highlight_style: HighlightStyle,
    /// Items per row in the grid layout, 1..=16.
    #[serde(default = "default_columns")]
    pub columns: u8,
}

pub fn default_columns() -> u8 {
    4
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextEl {
    pub text: String,
    pub x: Len,
    pub y: Len,
    pub font: String,
    pub size: u16,
    pub color: Rgb,
    pub align: Align,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub version: u32,
    pub background: Background,
    #[serde(default)]
    pub fonts: Vec<FontRef>,
    pub menu: Menu,
    pub title: Option<TextEl>,
    pub countdown: Option<TextEl>,
    pub hint: Option<TextEl>,
    /// Icon class (one of [`ICON_CLASSES`]) to image file name.
    #[serde(default)]
    pub icons: BTreeMap<String, String>,
    #[serde(default)]
    pub animation: Animation,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<Label>,
    #[serde(default)]
    pub pointer: Pointer,
}

/// One thing wrong with a theme; `path` is like `menu.size` (empty for whole-file errors).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: String,
    pub message: String,
}

fn problem(path: &str, message: impl Into<String>) -> Problem {
    Problem { path: path.to_string(), message: message.into() }
}

/// Parses `theme.json` text and validates it. Never panics on malformed input.
pub fn parse_theme(json: &str) -> Result<Theme, Vec<Problem>> {
    let mut de = serde_json::Deserializer::from_str(json);
    let theme: Theme = serde_path_to_error::deserialize(&mut de).map_err(|e| {
        let path = e.path().to_string();
        let path = if path == "." { String::new() } else { path };
        alloc::vec![Problem { path, message: e.inner().to_string() }]
    })?;
    let problems = validate(&theme);
    if problems.is_empty() {
        Ok(theme)
    } else {
        Err(problems)
    }
}

/// True when a part of `name` is a Windows device name (CON, PRN, AUX, NUL, COM0-9, LPT0-9, and
/// COM/LPT with ¹ ² ³), in any case and with any extension.
pub fn is_reserved_name(name: &str) -> bool {
    name.split(['/', '\\']).any(|part| {
        // Windows ignores the extension and trailing spaces: "con.png" and "CON .txt" are CON too.
        let base = part.split('.').next().unwrap_or(part).trim_end_matches(' ').to_ascii_uppercase();
        let numbered = |prefix: &str| {
            {
                // Windows reserves COM0-9 and LPT0-9, and the superscripts 1-3 as digits too.
                let mut digit = base.strip_prefix(prefix).map(str::chars);
                digit.as_mut().and_then(|d| d.next()).is_some_and(|c| c.is_ascii_digit() || "¹²³".contains(c))
                    && digit.and_then(|mut d| d.next()).is_none()
            }
        };
        matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
    })
}

fn check_file(out: &mut Vec<Problem>, path: &str, name: &str) {
    let bad = name.is_empty()
        || name.starts_with('/')
        || name.starts_with('\\')
        || name.contains(':')
        || name.split(['/', '\\']).any(|part| part == "..");
    if bad {
        out.push(problem(path, format!("\"{name}\" must be a relative file name without \"..\" or \":\"")));
    } else if is_reserved_name(name) {
        out.push(problem(path, format!("\"{name}\" is a Windows device name (like CON or NUL), not a file name")));
    } else if let Some(c) = name.chars().find(|&c| !fat_can_hold(c)) {
        out.push(problem(path, format!("\"{name}\" has a character the boot drive cannot hold in a file name ({c:?})")));
    }
}

/// Whether `c` can be in a file name the bootloader opens: UEFI passes names as UCS-2 (no characters
/// above U+FFFF), and FAT refuses control characters and `<>"|?*` (`:` and the separators are
/// checked separately).
pub fn fat_can_hold(c: char) -> bool {
    (c as u32) <= 0xFFFF && !c.is_control() && !"<>\"|?*".contains(c)
}

fn check_percent(out: &mut Vec<Problem>, path: &str, v: u8) {
    if v > 100 {
        out.push(problem(path, format!("{v} is out of range, expected 0-100")));
    }
}

fn check_size(out: &mut Vec<Problem>, path: &str, v: u16) {
    if !(MIN_TEXT..=MAX_TEXT).contains(&v) {
        out.push(problem(path, format!("{v} is out of range, expected {MIN_TEXT}-{MAX_TEXT}")));
    }
}

fn check_font(out: &mut Vec<Problem>, path: &str, t: &Theme, family: &str) {
    if !t.fonts.iter().any(|f| f.family == family) {
        out.push(problem(path, format!("font \"{family}\" is not listed in fonts")));
    }
}

fn check_len(out: &mut Vec<Problem>, path: &str, l: &Len) {
    if !l.pct.is_finite() {
        out.push(problem(path, "must be a finite number"));
    }
}

fn check_box(out: &mut Vec<Problem>, path: &str, b: &Box_) {
    check_percent(out, &format!("{path}.opacity"), b.opacity);
    if let Some(g) = &b.glass {
        if g.blur > MAX_BLUR {
            out.push(problem(&format!("{path}.glass.blur"), format!("{} is out of range, expected 0-{MAX_BLUR}", g.blur)));
        }
        check_percent(out, &format!("{path}.glass.tint_opacity"), g.tint_opacity);
        check_percent(out, &format!("{path}.glass.shine"), g.shine);
        check_percent(out, &format!("{path}.glass.border_opacity"), g.border_opacity);
    }
}

fn check_text(out: &mut Vec<Problem>, path: &str, t: &Theme, el: &Option<TextEl>) {
    if let Some(el) = el {
        check_len(out, &format!("{path}.x"), &el.x);
        check_len(out, &format!("{path}.y"), &el.y);
        check_size(out, &format!("{path}.size"), el.size);
        check_font(out, &format!("{path}.font"), t, &el.font);
    }
}

fn check_range(out: &mut Vec<Problem>, path: &str, v: u16, min: u16, max: u16) {
    if !(min..=max).contains(&v) {
        out.push(problem(path, format!("{v} is out of range, expected {min}-{max}")));
    }
}

fn check_animation(out: &mut Vec<Problem>, a: &Animation) {
    check_range(out, "animation.speed", a.speed, MIN_SPEED, MAX_SPEED);
    check_range(out, "animation.entrance.duration_ms", a.entrance.duration_ms, 0, MAX_DURATION_MS);
    check_range(out, "animation.entrance.stagger_ms", a.entrance.stagger_ms, 0, MAX_STAGGER_MS);
    check_range(out, "animation.entrance.distance", a.entrance.distance, 0, MAX_DISTANCE);
    check_range(out, "animation.highlight.duration_ms", a.highlight.duration_ms, 0, MAX_DURATION_MS);
    check_range(out, "animation.selected.icon_scale", a.selected.icon_scale, 100, MAX_ICON_SCALE);
    check_range(out, "animation.selected.duration_ms", a.selected.duration_ms, 0, MAX_DURATION_MS);
    check_range(out, "animation.idle.period_ms", a.idle.period_ms, MIN_PERIOD_MS, u16::MAX);
    check_percent(out, "animation.idle.amount", a.idle.amount);
    check_range(out, "animation.exit.duration_ms", a.exit.duration_ms, 0, MAX_DURATION_MS);
}

/// Semantic checks on an already-parsed theme.
pub fn validate(t: &Theme) -> Vec<Problem> {
    let mut out = Vec::new();
    if t.version != 1 {
        out.push(problem("version", format!("unsupported version {}, expected 1", t.version)));
    }
    if let Some(img) = &t.background.image {
        check_file(&mut out, "background.image", img);
    }
    check_percent(&mut out, "background.dim", t.background.dim);
    if let Some(e) = &t.background.effect {
        check_range(&mut out, "background.effect.speed", e.speed, MIN_SPEED, MAX_SPEED);
        check_range(&mut out, "background.effect.density", e.density.into(), 1, 100);
        if e.colors.len() > MAX_EFFECT_COLORS {
            out.push(problem("background.effect.colors", format!("{} colours, at most {MAX_EFFECT_COLORS} allowed", e.colors.len())));
        }
    }
    check_animation(&mut out, &t.animation);
    check_range(&mut out, "menu.columns", t.menu.columns.into(), 1, MAX_COLUMNS.into());
    if t.fonts.len() > MAX_FONTS {
        out.push(problem("fonts", format!("{} fonts, at most {MAX_FONTS} allowed", t.fonts.len())));
    }
    for (i, f) in t.fonts.iter().enumerate() {
        check_file(&mut out, &format!("fonts[{i}].file"), &f.file);
    }
    check_len(&mut out, "menu.rect.x", &t.menu.rect.x);
    check_len(&mut out, "menu.rect.y", &t.menu.rect.y);
    check_len(&mut out, "menu.rect.w", &t.menu.rect.w);
    check_len(&mut out, "menu.rect.h", &t.menu.rect.h);
    check_size(&mut out, "menu.size", t.menu.size);
    check_font(&mut out, "menu.font", t, &t.menu.font);
    check_box(&mut out, "menu.highlight", &t.menu.highlight);
    if let Some(p) = &t.menu.panel {
        check_box(&mut out, "menu.panel", p);
    }
    check_text(&mut out, "title", t, &t.title);
    check_text(&mut out, "countdown", t, &t.countdown);
    check_text(&mut out, "hint", t, &t.hint);
    for (class, file) in &t.icons {
        if !ICON_CLASSES.contains(&class.as_str()) {
            out.push(problem(&format!("icons.{class}"), format!("unknown icon class \"{class}\"")));
        }
        check_file(&mut out, &format!("icons.{class}"), file);
    }
    check_widgets(&mut out, t);
    check_range(&mut out, "pointer.size", t.pointer.size, MIN_POINTER, MAX_POINTER);
    if let Some(img) = &t.pointer.image {
        check_file(&mut out, "pointer.image", img);
    }
    out
}

/// Longest button or label text, and longest title a `boot` button names, in characters.
pub const MAX_WIDGET_CHARS: usize = 200;

fn check_chars(out: &mut Vec<Problem>, path: &str, text: &str) {
    let n = text.chars().count();
    if n > MAX_WIDGET_CHARS {
        out.push(problem(path, format!("{n} characters, at most {MAX_WIDGET_CHARS} allowed")));
    }
}

fn check_rect(out: &mut Vec<Problem>, path: &str, r: &Rect) {
    check_len(out, &format!("{path}.x"), &r.x);
    check_len(out, &format!("{path}.y"), &r.y);
    check_len(out, &format!("{path}.w"), &r.w);
    check_len(out, &format!("{path}.h"), &r.h);
}

/// The parts buttons and labels share.
#[allow(clippy::too_many_arguments)]
fn check_widget(out: &mut Vec<Problem>, t: &Theme, path: &str, rect: &Rect, image: &Option<String>, text: &Option<String>, font: &str, size: u16) {
    check_rect(out, &format!("{path}.rect"), rect);
    if let Some(img) = image {
        check_file(out, &format!("{path}.image"), img);
    }
    if let Some(text) = text {
        check_chars(out, &format!("{path}.text"), text);
    }
    check_font(out, &format!("{path}.font"), t, font);
    check_size(out, &format!("{path}.size"), size);
}

fn check_widgets(out: &mut Vec<Problem>, t: &Theme) {
    if t.buttons.len() > MAX_BUTTONS {
        out.push(problem("buttons", format!("{} buttons, at most {MAX_BUTTONS} allowed", t.buttons.len())));
    }
    if t.labels.len() > MAX_LABELS {
        out.push(problem("labels", format!("{} labels, at most {MAX_LABELS} allowed", t.labels.len())));
    }
    for (i, b) in t.buttons.iter().enumerate().take(MAX_BUTTONS) {
        let path = format!("buttons[{i}]");
        check_widget(out, t, &path, &b.rect, &b.image, &b.text, &b.font, b.size);
        check_box(out, &format!("{path}.box"), &b.r#box);
        check_box(out, &format!("{path}.focus_box"), &b.focus_box);
        if let ButtonAction::Boot { title } = &b.action {
            let at = format!("{path}.action.title");
            if title.trim().is_empty() {
                out.push(problem(&at, "names no menu entry: give the title of the entry to start"));
            }
            check_chars(out, &at, title);
        }
    }
    for (i, l) in t.labels.iter().enumerate().take(MAX_LABELS) {
        let path = format!("labels[{i}]");
        check_widget(out, t, &path, &l.rect, &l.image, &l.text, &l.font, l.size);
        if let Some(b) = &l.r#box {
            check_box(out, &format!("{path}.box"), b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r##"{
        "version": 1,
        "background": { "image": "bg.png", "fit": "fill", "color": "#102030", "dim": 40 },
        "fonts": [ { "file": "fonts/Main.ttf", "family": "Main" } ],
        "menu": {
            "rect": { "x": {"pct": 25.0, "px": 0}, "y": {"pct": 30.0, "px": -10},
                      "w": {"pct": 50.0, "px": 0}, "h": {"pct": 40.0, "px": 0} },
            "layout": "list", "item_height": 48, "spacing": 8, "font": "Main", "size": 24,
            "color": "#ffffff", "selected_color": "#000000",
            "highlight": { "color": "#ffcc00", "opacity": 90, "radius": 6, "padding": 4 },
            "panel": { "color": "#000000", "opacity": 50, "radius": 12, "padding": 16 },
            "icon_size": 32, "show_icons": true
        },
        "title": { "text": "Boot", "x": {"pct": 50.0, "px": 0}, "y": {"pct": 5.0, "px": 0},
                   "font": "Main", "size": 40, "color": "#eeeeee", "align": "center" },
        "countdown": null,
        "icons": { "windows": "icons/win.png", "reboot": "icons/reboot.png" }
    }"##;

    fn full() -> serde_json::Value {
        serde_json::from_str(FULL).unwrap()
    }

    fn parse(v: &serde_json::Value) -> Result<Theme, Vec<Problem>> {
        parse_theme(&v.to_string())
    }

    fn paths(r: Result<Theme, Vec<Problem>>) -> Vec<String> {
        r.unwrap_err().into_iter().map(|p| p.path).collect()
    }

    #[test]
    fn parses_full_example() {
        let t = parse_theme(FULL).unwrap();
        assert_eq!(t.version, 1);
        assert_eq!(t.background.image.as_deref(), Some("bg.png"));
        assert_eq!(t.background.fit, Fit::Fill);
        assert_eq!(t.background.color, Rgb(0x10, 0x20, 0x30));
        assert_eq!(t.background.dim, 40);
        assert_eq!(t.fonts, [FontRef { file: "fonts/Main.ttf".into(), family: "Main".into() }]);
        assert_eq!(t.menu.rect.y, Len { pct: 30.0, px: -10 });
        assert_eq!(t.menu.layout, MenuLayout::List);
        assert_eq!((t.menu.item_height, t.menu.spacing, t.menu.size), (48, 8, 24));
        assert_eq!(t.menu.selected_color, Rgb(0, 0, 0));
        assert_eq!(t.menu.highlight, Box_ { color: Rgb(0xff, 0xcc, 0), opacity: 90, radius: 6, padding: 4, glass: None });
        assert_eq!(t.menu.panel.as_ref().unwrap().padding, 16);
        assert_eq!((t.menu.icon_size, t.menu.show_icons), (32, true));
        let title = t.title.as_ref().unwrap();
        assert_eq!((title.text.as_str(), title.size, title.align), ("Boot", 40, Align::Center));
        assert!(t.countdown.is_none() && t.hint.is_none());
        assert_eq!(t.icons.get("windows").map(String::as_str), Some("icons/win.png"));
        // Round-trips through serde.
        assert_eq!(parse_theme(&serde_json::to_string(&t).unwrap()).unwrap(), t);
    }

    #[test]
    fn pointer_defaults_and_checks() {
        // Absent: the default pointer, on.
        let t = parse(&full()).unwrap();
        assert_eq!(t.pointer, Pointer::default());
        assert!(t.pointer.enabled);
        for size in [8, 24, 96] {
            let mut v = full();
            v["pointer"] = serde_json::json!({ "enabled": true, "style": "ring", "color": "#ff0000", "size": size });
            assert_eq!(parse(&v).unwrap().pointer.size, size);
        }
        for size in [0, 7, 97, 1000] {
            let mut v = full();
            v["pointer"] = serde_json::json!({ "enabled": true, "color": "#ffffff", "size": size });
            assert_eq!(paths(parse(&v)), ["pointer.size"], "{size}");
        }
        for image in ["../x.png", "C:/x.png", "con.png", "/abs.png", ""] {
            let mut v = full();
            v["pointer"] = serde_json::json!({ "enabled": true, "color": "#ffffff", "size": 24, "image": image });
            assert_eq!(paths(parse(&v)), ["pointer.image"], "{image}");
        }
        let mut v = full();
        v["pointer"] = serde_json::json!({ "enabled": false, "color": "#ffffff", "size": 24, "image": "cursor.png" });
        assert_eq!(parse(&v).unwrap().pointer.image.as_deref(), Some("cursor.png"));
    }

    #[test]
    fn unknown_fields_ignored() {
        let mut v = full();
        v["animation"] = serde_json::json!({ "kind": "fade" });
        v["menu"]["future"] = serde_json::json!(1);
        assert!(parse(&v).is_ok());
    }

    #[test]
    fn bad_colour() {
        for bad in ["red", "#12345", "#12345g", "123456"] {
            let mut v = full();
            v["menu"]["color"] = bad.into();
            assert_eq!(paths(parse(&v)), ["menu.color"], "{bad}");
        }
        let mut v = full();
        v["background"]["color"] = "red".into();
        assert_eq!(paths(parse(&v)), ["background.color"]);
    }

    #[test]
    fn opacity_out_of_range() {
        let mut v = full();
        v["menu"]["highlight"]["opacity"] = 500.into();
        // 500 does not fit a u8, so it is rejected while parsing; 101 is caught by validation.
        assert_eq!(paths(parse(&v)), ["menu.highlight.opacity"]);
        v["menu"]["highlight"]["opacity"] = 101.into();
        assert_eq!(paths(parse(&v)), ["menu.highlight.opacity"]);
        v["menu"]["highlight"]["opacity"] = 100.into();
        v["menu"]["panel"]["opacity"] = 101.into();
        assert_eq!(paths(parse(&v)), ["menu.panel.opacity"]);
        v["menu"]["panel"]["opacity"] = 0.into();
        v["background"]["dim"] = 101.into();
        assert_eq!(paths(parse(&v)), ["background.dim"]);
    }

    #[test]
    fn glass_ranges() {
        let glass = |v: &mut serde_json::Value, key: &str, n: u32| {
            v["menu"]["panel"]["glass"] = serde_json::json!({ "blur": 8, "tint": "#ffffff", "tint_opacity": 10, "shine": 20, "border": "#ffffff", "border_opacity": 30 });
            v["menu"]["panel"]["glass"][key] = n.into();
        };
        let mut v = full();
        glass(&mut v, "blur", 64);
        assert!(parse(&v).is_ok());
        glass(&mut v, "blur", 65);
        assert_eq!(paths(parse(&v)), ["menu.panel.glass.blur"]);
        for key in ["tint_opacity", "shine", "border_opacity"] {
            glass(&mut v, key, 101);
            assert_eq!(paths(parse(&v)), [format!("menu.panel.glass.{key}")]);
        }
        let mut v = full();
        v["menu"]["highlight"]["glass"] = serde_json::json!({ "blur": 200, "tint": "#000000", "border": "#ffffff" });
        assert_eq!(paths(parse(&v)), ["menu.highlight.glass.blur"]);
    }

    #[test]
    fn font_must_exist() {
        let mut v = full();
        v["menu"]["font"] = "Nope".into();
        assert_eq!(paths(parse(&v)), ["menu.font"]);
        let mut v = full();
        v["title"]["font"] = "Nope".into();
        assert_eq!(paths(parse(&v)), ["title.font"]);
    }

    #[test]
    fn text_size_limits() {
        for (size, ok) in [(7, false), (8, true), (200, true), (201, false)] {
            let mut v = full();
            v["menu"]["size"] = size.into();
            assert_eq!(parse(&v).is_ok(), ok, "menu.size {size}");
            let mut v = full();
            v["title"]["size"] = size.into();
            assert_eq!(parse(&v).is_ok(), ok, "title.size {size}");
        }
    }

    #[test]
    fn too_many_fonts() {
        let mut v = full();
        let fonts: Vec<_> = (0..9)
            .map(|i| serde_json::json!({ "file": format!("f{i}.ttf"), "family": if i == 0 { "Main".to_string() } else { format!("F{i}") } }))
            .collect();
        v["fonts"] = fonts.into();
        assert_eq!(paths(parse(&v)), ["fonts"]);
        v["fonts"].as_array_mut().unwrap().pop();
        assert!(parse(&v).is_ok());
    }

    #[test]
    fn bad_icon_class() {
        let mut v = full();
        v["icons"]["beos"] = "icons/b.png".into();
        assert_eq!(paths(parse(&v)), ["icons.beos"]);
    }

    #[test]
    fn bad_file_names() {
        for bad in ["../x.png", "C:\\x.png", "\\\\server\\x", "/etc/x.png", "a/../x.png", ""] {
            let mut v = full();
            v["background"]["image"] = bad.into();
            assert_eq!(paths(parse(&v)), ["background.image"], "{bad:?}");
            let mut v = full();
            v["icons"]["windows"] = bad.into();
            assert_eq!(paths(parse(&v)), ["icons.windows"], "{bad:?}");
            let mut v = full();
            v["fonts"][0]["file"] = bad.into();
            assert_eq!(paths(parse(&v)), ["fonts[0].file"], "{bad:?}");
        }
    }

    /// Windows device names open the device instead of a file there, so a theme cannot use them.
    #[test]
    fn reserved_device_names_refused() {
        for bad in ["CON", "con.png", "icons/NUL.png", "Aux.jpg", "prn", "COM1.png", "lpt9.ttf", "images\\com3", "CON .png", "nul.tar.gz", "COM0.png", "lpt0", "COM¹.png", "lpt³.txt", "Com².jpg"] {
            let mut v = full();
            v["icons"]["windows"] = bad.into();
            assert_eq!(paths(parse(&v)), ["icons.windows"], "{bad:?}");
            assert!(is_reserved_name(bad), "{bad:?}");
        }
        for fine in ["console.png", "com10.png", "icons/aux1.png", "nullable.png", "COM.png", "lpt.png", "connect/x.png", "COM⁴.png", "lpt¹¹.png"] {
            let mut v = full();
            v["icons"]["windows"] = fine.into();
            assert!(parse(&v).is_ok(), "{fine:?}");
            assert!(!is_reserved_name(fine), "{fine:?}");
        }
    }

    /// Names UEFI or FAT cannot open: characters outside UCS-2 (UEFI paths are UCS-2), and the
    /// characters FAT does not allow in a name.
    #[test]
    fn names_fat_cannot_hold_refused() {
        for bad in ["\u{1F600}.png", "icons/a\u{10000}.png", "a<b.png", "a>b.png", "a\"b.png", "a|b.png", "a?.png", "*.png", "a\tb.png", "a\u{7f}.png", "x\u{1}.png"] {
            let mut v = full();
            v["icons"]["windows"] = bad.into();
            assert_eq!(paths(parse(&v)), ["icons.windows"], "{bad:?}");
            let mut v = full();
            v["fonts"][0]["file"] = bad.into();
            assert_eq!(paths(parse(&v)), ["fonts[0].file"], "{bad:?}");
        }
        for fine in ["caf\u{e9}.png", "\u{4e2d}\u{6587}.png", "a b+c,d;e=f[g]h.png", "icons\\x.png", "\u{fffd}a.png"] {
            let mut v = full();
            v["icons"]["windows"] = fine.into();
            assert!(parse(&v).is_ok(), "{fine:?}");
        }
    }

    #[test]
    fn wrong_type_is_problem_not_panic() {
        let mut v = full();
        v["menu"]["size"] = "big".into();
        assert_eq!(paths(parse(&v)), ["menu.size"]);
        assert!(parse_theme("not json").is_err());
        assert!(parse_theme("").is_err());
        assert!(parse_theme("[]").is_err());
    }

    #[test]
    fn non_finite_pct_is_a_problem() {
        // 1e50 does not fit an f32, so it deserialises to infinity.
        let mut v = full();
        v["menu"]["rect"]["x"]["pct"] = serde_json::json!(1e50);
        assert_eq!(paths(parse(&v)), ["menu.rect.x"]);
        let mut v = full();
        v["title"]["y"]["pct"] = serde_json::json!(-1e50);
        assert_eq!(paths(parse(&v)), ["title.y"]);
        // NaN cannot come from JSON but can from code.
        let mut t = parse_theme(FULL).unwrap();
        t.menu.rect.h.pct = f32::NAN;
        let p = validate(&t);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].path, "menu.rect.h");
    }

    #[test]
    fn version_must_be_1() {
        let mut v = full();
        v["version"] = 2.into();
        assert_eq!(paths(parse(&v)), ["version"]);
    }

    /// FULL with one button and one label.
    fn with_widgets() -> serde_json::Value {
        let mut v = full();
        let rect = serde_json::json!({ "x": {"pct": 95.0, "px": -48}, "y": {"pct": 2.0, "px": 0}, "w": {"pct": 0.0, "px": 48}, "h": {"pct": 0.0, "px": 48} });
        let b = serde_json::json!({ "color": "#ffffff", "opacity": 40, "radius": 8, "padding": 6 });
        v["buttons"] = serde_json::json!([{
            "rect": rect, "image": "icons/power.png", "text": "Off", "font": "Main", "size": 18, "color": "#ffffff",
            "box": b, "focus_color": "#000000", "focus_box": b, "action": { "kind": "poweroff" }
        }]);
        v["labels"] = serde_json::json!([{
            "rect": rect, "image": null, "text": "It is {time}", "font": "Main", "size": 18, "color": "#ffffff", "align": "right"
        }]);
        v
    }

    #[test]
    fn buttons_and_labels_parse() {
        let t = parse(&with_widgets()).unwrap();
        assert_eq!(t.buttons.len(), 1);
        assert_eq!(t.buttons[0].action, ButtonAction::Poweroff);
        assert_eq!(t.labels[0].r#box, None);
        assert_eq!(parse_theme(&serde_json::to_string(&t).unwrap()).unwrap(), t);
        for (action, want) in [
            (serde_json::json!({ "kind": "restart" }), ButtonAction::Restart),
            (serde_json::json!({ "kind": "firmware" }), ButtonAction::Firmware),
            (serde_json::json!({ "kind": "boot", "title": "Windows" }), ButtonAction::Boot { title: "Windows".into() }),
            (serde_json::json!({ "kind": "theme", "next": true }), ButtonAction::Theme { next: true }),
            (serde_json::json!({ "kind": "theme" }), ButtonAction::Theme { next: false }),
        ] {
            let mut v = with_widgets();
            v["buttons"][0]["action"] = action;
            assert_eq!(parse(&v).unwrap().buttons[0].action, want);
        }
        let mut v = with_widgets();
        v["buttons"][0]["action"] = serde_json::json!({ "kind": "format-disk" });
        assert_eq!(paths(parse(&v)), ["buttons[0].action.kind"]);
    }

    #[test]
    fn widget_limits() {
        let mut v = with_widgets();
        let b = v["buttons"][0].clone();
        let l = v["labels"][0].clone();
        v["buttons"] = serde_json::Value::Array(alloc::vec![b; MAX_BUTTONS]);
        v["labels"] = serde_json::Value::Array(alloc::vec![l; MAX_LABELS]);
        assert!(parse(&v).is_ok());
        let (b, l) = (v["buttons"][0].clone(), v["labels"][0].clone());
        v["buttons"].as_array_mut().unwrap().push(b);
        v["labels"].as_array_mut().unwrap().push(l);
        assert_eq!(paths(parse(&v)), ["buttons", "labels"]);
    }

    #[test]
    fn widget_fields_checked() {
        let cases: [(&str, fn(&mut serde_json::Value), &str); 16] = [
            ("bad image", |v| v["buttons"][0]["image"] = "../x.png".into(), "buttons[0].image"),
            ("device image", |v| v["labels"][0]["image"] = "CON.png".into(), "labels[0].image"),
            ("font", |v| v["buttons"][0]["font"] = "Nope".into(), "buttons[0].font"),
            ("label font", |v| v["labels"][0]["font"] = "Nope".into(), "labels[0].font"),
            ("small", |v| v["buttons"][0]["size"] = 7.into(), "buttons[0].size"),
            ("big", |v| v["labels"][0]["size"] = 201.into(), "labels[0].size"),
            ("pct", |v| v["buttons"][0]["rect"]["w"]["pct"] = serde_json::json!(1e50), "buttons[0].rect.w"),
            ("label pct", |v| v["labels"][0]["rect"]["y"]["pct"] = serde_json::json!(-1e50), "labels[0].rect.y"),
            ("box", |v| v["buttons"][0]["box"]["opacity"] = 101.into(), "buttons[0].box.opacity"),
            ("focus box", |v| v["buttons"][0]["focus_box"]["opacity"] = 101.into(), "buttons[0].focus_box.opacity"),
            ("label box", |v| v["labels"][0]["box"] = serde_json::json!({ "color": "#000000", "opacity": 101, "radius": 0, "padding": 0 }), "labels[0].box.opacity"),
            ("long text", |v| v["buttons"][0]["text"] = "x".repeat(201).into(), "buttons[0].text"),
            ("long label", |v| v["labels"][0]["text"] = "é".repeat(201).into(), "labels[0].text"),
            ("empty title", |v| v["buttons"][0]["action"] = serde_json::json!({ "kind": "boot", "title": "" }), "buttons[0].action.title"),
            ("long title", |v| v["buttons"][0]["action"] = serde_json::json!({ "kind": "boot", "title": "t".repeat(201) }), "buttons[0].action.title"),
            ("blank title", |v| v["buttons"][0]["action"] = serde_json::json!({ "kind": "boot", "title": "   " }), "buttons[0].action.title"),
        ];
        for (what, edit, path) in cases {
            let mut v = with_widgets();
            edit(&mut v);
            assert_eq!(paths(parse(&v)), [path], "{what}");
        }
        // At the limits.
        let mut v = with_widgets();
        v["buttons"][0]["text"] = "é".repeat(200).into();
        v["labels"][0]["text"] = serde_json::Value::Null;
        v["buttons"][0]["action"] = serde_json::json!({ "kind": "boot", "title": "t".repeat(200) });
        assert!(parse(&v).is_ok());
    }

    #[test]
    fn multiple_problems_reported_together() {
        let mut v = full();
        v["version"] = 2.into();
        v["menu"]["font"] = "Nope".into();
        assert_eq!(paths(parse(&v)), ["version", "menu.font"]);
    }
}
