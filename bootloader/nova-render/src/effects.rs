//! Procedural live backgrounds. A frame is a pure function of the time, so the preview at time t
//! is the boot screen at time t.

use crate::assets::Assets;
use crate::canvas::Canvas;
use crate::motion::Effect;

/// Draws `effect` over `out` (the still background) as it looks at `time_ms`. `font` is the
/// family used by effects that draw characters.
pub fn draw_effect(out: &mut Canvas, effect: &Effect, time_ms: u32, assets: &Assets, font: &str) {
    let _ = (out, effect, time_ms, assets, font);
}
