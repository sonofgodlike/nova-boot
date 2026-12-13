//! Where the mouse pointer is: turns what Simple Pointer (relative) and Absolute Pointer devices
//! report into a screen position, and tracks the left button and when the pointer last moved.
//! Pure arithmetic, so it is tested on the host; `nova-boot` does the polling.

/// The pointer is hidden after this long without movement.
pub const HIDE_MS: u64 = 3000;

/// Millimetres of mouse travel that cross the whole screen width (a Simple Pointer reports
/// counts and how many counts make a millimetre).
const MM_PER_SCREEN: i64 = 200;
/// Counts per millimetre assumed when a device does not say.
const DEFAULT_RES: u64 = 8;
/// The pointer stays hidden, and clicks and hover are ignored, until it has travelled this many
/// pixels in total (a nudge, jitter or a tablet's first report is not use).
pub const REVEAL_PX: u32 = 4;
/// Travel that is this long ago no longer adds up to [`REVEAL_PX`].
const TRAVEL_MS: u64 = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    w: i32,
    h: i32,
    pub x: i32,
    pub y: i32,
    /// Motion not yet worth a whole pixel, in `counts * pixels`.
    rest: (i64, i64),
    /// When the pointer last moved or clicked; `None` until it first does.
    active_at: Option<u64>,
    left: bool,
    /// Whether it has travelled [`REVEAL_PX`] (or been revealed by a touch).
    revealed: bool,
    /// Pixels travelled while hidden, and when it last moved.
    travel: u32,
    travel_at: u64,
    /// An absolute device has reported: its first report only places the pointer.
    abs_seen: bool,
}

impl Cursor {
    /// A cursor in the middle of a `w` x `h` screen (hidden until it moves).
    pub fn new(w: u32, h: u32) -> Cursor {
        let (w, h) = (w.clamp(1, i32::MAX as u32) as i32, h.clamp(1, i32::MAX as u32) as i32);
        Cursor { w, h, x: w / 2, y: h / 2, rest: (0, 0), active_at: None, left: false, revealed: false, travel: 0, travel_at: 0, abs_seen: false }
    }

    /// Moves by `dx`, `dy` counts of a relative device with `res_x`, `res_y` counts per mm
    /// (0 = unknown). Returns whether the position changed.
    pub fn relative(&mut self, dx: i32, dy: i32, res_x: u64, res_y: u64, now: u64) -> bool {
        let before = (self.x, self.y);
        let den = |res: u64| (if res == 0 { DEFAULT_RES } else { res.min(1_000_000) } as i64) * MM_PER_SCREEN;
        let step = |rest: &mut i64, d: i32, screen: i32, den: i64| -> i32 {
            *rest += d as i64 * screen as i64;
            let px = *rest / den;
            *rest -= px * den;
            px.clamp(-(screen as i64) * 2, screen as i64 * 2) as i32
        };
        let (px, py) = (step(&mut self.rest.0, dx, self.w, den(res_x)), step(&mut self.rest.1, dy, self.w, den(res_y)));
        self.x = (self.x + px).clamp(0, self.w - 1);
        self.y = (self.y + py).clamp(0, self.h - 1);
        self.finish(before, now)
    }

    /// Jumps to where an absolute device reports `(x, y)`, its range being `min..=max` on each
    /// axis (`min`, `max` as `((x, y), (x, y))`). Returns whether the position changed; a device
    /// with an empty range is ignored.
    pub fn absolute(&mut self, (x, y): (u64, u64), min: (u64, u64), max: (u64, u64), now: u64) -> bool {
        let before = (self.x, self.y);
        let map = |v: u64, min: u64, max: u64, screen: i32| -> Option<i32> {
            if max <= min {
                return None;
            }
            let v = v.clamp(min, max);
            Some(((v - min) as u128 * (screen as u128 - 1) / (max - min) as u128) as i32)
        };
        if let (Some(mx), Some(my)) = (map(x, min.0, max.0, self.w), map(y, min.1, max.1, self.h)) {
            self.x = mx;
            self.y = my;
            if !self.abs_seen {
                // The first report says where the tablet is, not that anything moved.
                self.abs_seen = true;
                return false;
            }
        }
        self.finish(before, now)
    }

    fn finish(&mut self, before: (i32, i32), now: u64) -> bool {
        let d = (self.x - before.0).unsigned_abs() + (self.y - before.1).unsigned_abs();
        if d == 0 {
            return false;
        }
        if !self.revealed {
            if now.saturating_sub(self.travel_at) >= TRAVEL_MS {
                self.travel = 0;
            }
            self.travel_at = now;
            self.travel = self.travel.saturating_add(d);
            self.revealed = self.travel >= REVEAL_PX;
        }
        if self.revealed {
            self.active_at = Some(now);
        }
        self.revealed
    }

    /// Whether the pointer has really moved (or been touched): until then it is hidden and
    /// nothing it is over counts.
    pub fn revealed(&self) -> bool {
        self.revealed
    }

    /// Shows the pointer at once (a touch on a touch screen).
    pub fn reveal(&mut self, now: u64) {
        self.revealed = true;
        self.active_at = Some(now);
    }

    /// Feeds the left button's state (any device); true on the press edge, once the pointer is
    /// revealed. A click also counts as activity.
    pub fn press(&mut self, down: bool, now: u64) -> bool {
        let edge = down && !self.left && self.revealed;
        self.left = down;
        if edge {
            self.active_at = Some(now);
        }
        edge
    }

    /// Whether the pointer is drawn at `now`: it has moved or clicked, less than [`HIDE_MS`] ago.
    pub fn visible(&self, now: u64) -> bool {
        self.active_at.is_some_and(|at| now.saturating_sub(at) < HIDE_MS)
    }

    /// Whether the pointer moved or clicked in the last `ms` (to keep the frame loop quick).
    pub fn active_within(&self, now: u64, ms: u64) -> bool {
        self.active_at.is_some_and(|at| now.saturating_sub(at) < ms)
    }

    /// The time the pointer's visibility ends, if it is shown.
    pub fn hides_at(&self) -> Option<u64> {
        self.active_at.map(|at| at.saturating_add(HIDE_MS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_centred_and_hidden() {
        let c = Cursor::new(1920, 1080);
        assert_eq!((c.x, c.y), (960, 540));
        assert!(!c.visible(0) && !c.visible(100_000));
    }

    #[test]
    fn relative_is_scaled_by_resolution_and_screen() {
        let mut c = Cursor::new(1600, 900);
        // 8 counts/mm: 1600 px per 200 mm = 8 px/mm = 1 px per count.
        assert!(c.relative(10, -5, 8, 8, 1));
        assert_eq!((c.x, c.y), (810, 445));
        // A finer device (16 counts/mm) moves half as far per count.
        c.relative(10, 0, 16, 16, 2);
        assert_eq!(c.x, 815);
        // Unknown resolution counts as 8.
        c.relative(10, 0, 0, 0, 3);
        assert_eq!(c.x, 825);
    }

    #[test]
    fn small_motion_adds_up() {
        let mut c = Cursor::new(1600, 900);
        let start = c.x;
        for t in 0..32 {
            c.relative(1, 0, 32, 32, t); // 0.25 px per count
        }
        assert_eq!(c.x, start + 8);
    }

    #[test]
    fn relative_clamps_to_the_screen() {
        let mut c = Cursor::new(100, 50);
        c.relative(i32::MAX, i32::MAX, 1, 1, 1);
        assert_eq!((c.x, c.y), (99, 49));
        c.relative(i32::MIN, i32::MIN, 1, 1, 2);
        assert_eq!((c.x, c.y), (0, 0));
        assert!(!c.relative(-5, -5, 8, 8, 3), "pushing against the edge is not movement");
    }

    #[test]
    fn absolute_maps_range_to_screen() {
        let mut c = Cursor::new(1000, 500);
        assert!(!c.absolute((0, 0), (0, 0), (32767, 32767), 1), "first report only places it");
        assert_eq!((c.x, c.y), (0, 0));
        c.absolute((32767, 32767), (0, 0), (32767, 32767), 2);
        assert_eq!((c.x, c.y), (999, 499));
        c.absolute((16383, 16383), (0, 0), (32767, 32767), 3);
        assert_eq!((c.x, c.y), (499, 249));
        // Offset range, value outside it.
        c.absolute((5, 100), (10, 100), (110, 200), 4);
        assert_eq!((c.x, c.y), (0, 0));
        // Empty range: ignored.
        assert!(!c.absolute((5, 5), (10, 10), (10, 10), 5));
        assert_eq!((c.x, c.y), (0, 0));
        // Huge values do not overflow.
        c.absolute((u64::MAX, u64::MAX), (0, 0), (u64::MAX, u64::MAX), 6);
        assert_eq!((c.x, c.y), (999, 499));
    }

    #[test]
    fn press_edge_and_visibility() {
        let mut c = Cursor::new(100, 100);
        assert!(!c.press(true, 5), "a click before the pointer moved is ignored");
        assert!(!c.press(false, 6));
        c.relative(100, 100, 8, 8, 8);
        assert!(!c.press(false, 0));
        assert!(c.press(true, 10));
        assert!(!c.press(true, 20), "held is not a new press");
        assert!(!c.press(false, 30));
        assert!(c.press(true, 40));
        assert!(c.visible(40));
        assert!(c.visible(40 + HIDE_MS - 1));
        assert!(!c.visible(40 + HIDE_MS));
        // Movement shows it again.
        c.relative(100, 100, 8, 8, 10_000);
        assert!(c.visible(10_001) && c.active_within(10_050, 100) && !c.active_within(10_100, 100));
        assert_eq!(c.hides_at(), Some(10_000 + HIDE_MS));
    }

    #[test]
    fn jitter_below_the_threshold_keeps_it_hidden() {
        let mut c = Cursor::new(1600, 900);
        assert!(!c.relative(1, 0, 8, 8, 10), "1 px is not use");
        assert!(!c.relative(0, 2, 8, 8, 20));
        assert!(!c.revealed() && !c.visible(20) && !c.active_within(20, 100));
        assert!(!c.press(true, 30));
        // Reaching 4 px in total shows it.
        assert!(c.relative(1, 0, 8, 8, 40));
        assert!(c.revealed() && c.visible(40));
        // Nudges far apart in time do not add up.
        let mut c = Cursor::new(1600, 900);
        for t in 0..8 {
            assert!(!c.relative(1, 0, 8, 8, t * 2000));
        }
        assert!(!c.revealed());
    }

    #[test]
    fn a_tablets_first_report_is_not_movement() {
        let mut c = Cursor::new(1000, 500);
        assert!(!c.absolute((0, 0), (0, 0), (32767, 32767), 1));
        assert_eq!((c.x, c.y), (0, 0));
        assert!(!c.revealed());
        assert!(c.absolute((32767, 32767), (0, 0), (32767, 32767), 2));
        assert!(c.revealed());
    }

    #[test]
    fn a_touch_reveals() {
        let mut c = Cursor::new(1000, 500);
        c.absolute((100, 100), (0, 0), (1000, 1000), 1);
        c.reveal(1);
        assert!(c.visible(2) && c.press(true, 2));
    }
}
