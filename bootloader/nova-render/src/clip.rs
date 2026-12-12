//! Animated background images (APNG).

use crate::canvas::Canvas;
use crate::theme::{Fit, Rgb};
use alloc::vec::Vec;

/// The frames of an animated image, each `width * height` XRGB pixels already composited over the
/// background colour, and how long each shows.
pub struct Clip {
    pub width: u32,
    pub height: u32,
    pub frames: Vec<Vec<u32>>,
    pub delays_ms: Vec<u32>,
}

/// Draws the frame showing at `time_ms` (looping) over the whole of `out`, placed as `fit` says,
/// with `fallback` around it.
pub fn draw_clip(out: &mut Canvas, clip: &Clip, time_ms: u32, fit: Fit, fallback: Rgb) {
    let _ = (out, clip, time_ms, fit, fallback);
}
