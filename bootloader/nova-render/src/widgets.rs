//! Buttons and labels placed anywhere on the screen. (Filled in by the buttons work.)

use crate::canvas::PxRect;
use crate::theme::Theme;
use alloc::vec::Vec;

/// Where each of `theme.buttons` is on a `w` x `h` screen, in order.
pub fn button_rects(theme: &Theme, w: u32, h: u32) -> Vec<PxRect> {
    let _ = (theme, w, h);
    Vec::new()
}

/// The button under (`x`, `y`), if any (the last drawn wins).
pub fn button_at(theme: &Theme, w: u32, h: u32, x: i32, y: i32) -> Option<usize> {
    button_rects(theme, w, h).iter().rposition(|r| x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h)
}
