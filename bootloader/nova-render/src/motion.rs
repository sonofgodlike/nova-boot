//! The theme's motion and live-background settings. Every field has a default that means "off", so
//! themes written before animations look exactly as they did.

use crate::theme::Rgb;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use serde::de::{self, Deserializer};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

pub const MIN_SPEED: u16 = 25;
pub const MAX_SPEED: u16 = 400;
pub const MAX_DURATION_MS: u16 = 10_000;
pub const MAX_STAGGER_MS: u16 = 1_000;
pub const MAX_DISTANCE: u16 = 1_000;
pub const MIN_PERIOD_MS: u16 = 200;
pub const MAX_ICON_SCALE: u16 = 200;
pub const MAX_EFFECT_COLORS: usize = 4;
pub const MAX_COLUMNS: u8 = 16;

/// A CSS-style cubic bezier from (0,0) to (1,1); control points in thousandths
/// `[x1, y1, x2, y2]`. Written in theme.json as a name or `"cubic-bezier(x1,y1,x2,y2)"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Easing(pub [i32; 4]);

pub const EASINGS: [(&str, [i32; 4]); 9] = [
    ("linear", [0, 0, 1000, 1000]),
    ("ease", [250, 100, 250, 1000]),
    ("ease-in", [420, 0, 1000, 1000]),
    ("ease-out", [0, 0, 580, 1000]),
    ("ease-in-out", [420, 0, 580, 1000]),
    ("ease-in-cubic", [320, 0, 670, 0]),
    ("ease-out-cubic", [330, 1000, 680, 1000]),
    ("ease-out-quint", [220, 1000, 360, 1000]),
    ("ease-out-back", [340, 1560, 640, 1000]),
];

impl Default for Easing {
    fn default() -> Self {
        Easing([330, 1000, 680, 1000])
    }
}

impl Easing {
    /// `None` when the text is not a known name or a well-formed cubic bezier with x in 0..=1 and
    /// y in -2..=3.
    pub fn parse(s: &str) -> Option<Easing> {
        if let Some((_, p)) = EASINGS.iter().find(|(n, _)| *n == s) {
            return Some(Easing(*p));
        }
        let inner = s.strip_prefix("cubic-bezier(")?.strip_suffix(')')?;
        let mut p = [0i32; 4];
        let mut parts = inner.split(',');
        for (i, v) in p.iter_mut().enumerate() {
            let f: f32 = parts.next()?.trim().parse().ok()?;
            let ok = if i % 2 == 0 { (0.0..=1.0).contains(&f) } else { (-2.0..=3.0).contains(&f) };
            if !ok {
                return None;
            }
            *v = (f * 1000.0 + if f < 0.0 { -0.5 } else { 0.5 }) as i32;
        }
        parts.next().is_none().then_some(Easing(p))
    }

    /// The preset name, or the `cubic-bezier(...)` form.
    pub fn name(&self) -> String {
        if let Some((n, _)) = EASINGS.iter().find(|(_, p)| *p == self.0) {
            return (*n).into();
        }
        let f = |v: i32| v as f32 / 1000.0;
        format!("cubic-bezier({},{},{},{})", f(self.0[0]), f(self.0[1]), f(self.0[2]), f(self.0[3]))
    }
}

impl Serialize for Easing {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.name())
    }
}

impl<'de> Deserialize<'de> for Easing {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Easing::parse(&s).ok_or_else(|| de::Error::custom(format!("expected an easing name or \"cubic-bezier(x1,y1,x2,y2)\", got \"{s}\"")))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntranceStyle {
    #[default]
    None,
    /// Items fade in.
    Fade,
    /// Items fade in while moving up `distance` pixels.
    Rise,
    /// Items fade in while moving right `distance` pixels.
    Slide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entrance {
    pub style: EntranceStyle,
    pub duration_ms: u16,
    /// Delay between one menu item starting and the next.
    pub stagger_ms: u16,
    pub distance: u16,
    pub easing: Easing,
}

impl Default for Entrance {
    fn default() -> Self {
        Entrance { style: EntranceStyle::None, duration_ms: 320, stagger_ms: 45, distance: 24, easing: Easing::default() }
    }
}

/// The highlight moving from the old selected item to the new one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glide {
    /// 0 jumps.
    pub duration_ms: u16,
    pub easing: Easing,
}

/// What the selected item's icon does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelectedFx {
    /// Percent of the icon size, 100..=200.
    pub icon_scale: u16,
    pub duration_ms: u16,
    pub easing: Easing,
}

impl Default for SelectedFx {
    fn default() -> Self {
        SelectedFx { icon_scale: 100, duration_ms: 160, easing: Easing::default() }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IdleStyle {
    #[default]
    None,
    /// The highlight's opacity swells and fades.
    Breathe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Idle {
    pub style: IdleStyle,
    pub period_ms: u16,
    /// Percent of opacity swung, 0..=100.
    pub amount: u8,
}

impl Default for Idle {
    fn default() -> Self {
        Idle { style: IdleStyle::None, period_ms: 2400, amount: 25 }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExitStyle {
    #[default]
    None,
    /// The whole screen fades to black.
    Fade,
    /// The chosen icon grows while everything fades to black.
    Zoom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exit {
    pub style: ExitStyle,
    pub duration_ms: u16,
    pub easing: Easing,
}

impl Default for Exit {
    fn default() -> Self {
        Exit { style: ExitStyle::None, duration_ms: 350, easing: Easing([320, 0, 670, 0]) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Animation {
    /// Percent; 200 plays everything twice as fast. Also speeds the background effect and clip.
    pub speed: u16,
    pub entrance: Entrance,
    pub highlight: Glide,
    pub selected: SelectedFx,
    pub idle: Idle,
    pub exit: Exit,
}

impl Default for Animation {
    fn default() -> Self {
        Animation {
            speed: 100,
            entrance: Entrance::default(),
            highlight: Glide::default(),
            selected: SelectedFx::default(),
            idle: Idle::default(),
            exit: Exit::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EffectKind {
    /// Slowly drifting colour blend of `colors`; replaces the background image.
    Gradient,
    /// Stars flying outwards, over the background.
    Starfield,
    /// Falling columns of characters (menu font), over the background.
    Matrix,
    /// Falling flakes, over the background.
    Snow,
}

/// A procedural live background.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effect {
    pub kind: EffectKind,
    /// Percent, 25..=400.
    #[serde(default = "hundred")]
    pub speed: u16,
    /// How many stars, flakes or columns: 1..=100.
    #[serde(default = "half")]
    pub density: u8,
    /// Up to 4; empty uses the effect's own colours.
    #[serde(default)]
    pub colors: Vec<Rgb>,
    #[serde(default)]
    pub seed: u32,
}

fn hundred() -> u16 {
    100
}

fn half() -> u8 {
    50
}

/// How the selected item is marked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HighlightStyle {
    #[default]
    Fill,
    /// A 2 px border.
    Outline,
    /// A 3 px bar under the item.
    Underline,
    /// A 4 px bar at the item's left.
    Bar,
    /// A soft glow around the item.
    Glow,
    /// A fully rounded pill that stretches as it slides to the new item.
    Pill,
    /// The selected item grows a little, then settles.
    Pop,
    /// A light sweep crosses the selected item.
    Shine,
    /// The highlight overshoots the new item and springs back.
    Bounce,
}
