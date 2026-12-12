//! Animation timing: remembers when things happened and says where each animation stands at a
//! given time. Pure and integer-based, so the app preview and the boot screen agree.

use crate::theme::Theme;

/// Where the animations stand at one moment. All times are in theme milliseconds: real
/// milliseconds already scaled by `animation.speed`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pose {
    /// Since the menu appeared.
    pub time_ms: u32,
    /// The item selected before the current one.
    pub from: usize,
    /// Since the selection last changed.
    pub since_select_ms: u32,
    /// Since an entry was launched, while the exit animation plays.
    pub exit_ms: Option<u32>,
}

/// `now_ms` is any clock in real milliseconds that only goes forward.
#[derive(Debug, Clone, Copy)]
pub struct Animator {
    pub shown_at: u64,
    pub selected: usize,
    pub from: usize,
    pub selected_at: u64,
    pub launched_at: Option<u64>,
}

impl Animator {
    pub fn new(selected: usize, now_ms: u64) -> Animator {
        Animator { shown_at: now_ms, selected, from: selected, selected_at: now_ms, launched_at: None }
    }

    pub fn select(&mut self, index: usize, now_ms: u64) {
        if index != self.selected {
            self.from = self.selected;
            self.selected = index;
            self.selected_at = now_ms;
        }
    }

    pub fn launch(&mut self, now_ms: u64) {
        self.launched_at = Some(now_ms);
    }

    pub fn pose(&self, theme: &Theme, now_ms: u64) -> Pose {
        let scaled = |since: u64| (now_ms.saturating_sub(since).saturating_mul(theme.animation.speed as u64) / 100).min(u32::MAX as u64) as u32;
        Pose {
            time_ms: scaled(self.shown_at),
            from: self.from,
            since_select_ms: scaled(self.selected_at),
            exit_ms: self.launched_at.map(scaled),
        }
    }

    /// Whether the picture is still changing on its own, so another frame is needed.
    /// `items` is the number of menu entries; `clip` whether the background is an animated image.
    pub fn busy(&self, theme: &Theme, clip: bool, items: usize, now_ms: u64) -> bool {
        // Filled in with the renderer's animation work.
        let _ = (theme, clip, items, now_ms);
        false
    }

    /// Whether the exit animation has finished (true at once without one).
    pub fn exit_done(&self, theme: &Theme, now_ms: u64) -> bool {
        let _ = (theme, now_ms);
        true
    }
}
