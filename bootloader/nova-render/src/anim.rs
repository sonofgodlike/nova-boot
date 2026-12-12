//! Animation timing: remembers when things happened and says where each animation stands at a
//! given time. Pure and integer-based, so the app preview and the boot screen agree.

use crate::motion::{Animation, Easing, EntranceStyle, ExitStyle, IdleStyle};
use crate::theme::Theme;

/// Fixed-point 1.0 for progress values (Q12). Eased progress may go below 0 or above `ONE` when
/// the easing overshoots.
pub const ONE: i32 = 4096;

/// A bezier coordinate in thousandths to Q12, rounded.
fn q12(v: i32) -> i64 {
    let v = v as i64 * ONE as i64;
    if v >= 0 {
        (v + 500) / 1000
    } else {
        (v - 500) / 1000
    }
}

/// One coordinate of the bezier through 0, `a`, `b`, 1 (Q12) at parameter `s` (Q12).
fn bezier(a: i64, b: i64, s: i64) -> i64 {
    let one = ONE as i64;
    let u = one - s;
    (3 * a * u * u * s + 3 * b * u * s * s + one * s * s * s) >> 36
}

/// `easing` at `t` of `duration` (any unit), as Q12 progress: 0 at the start, exactly [`ONE`] at
/// and after the end (and when `duration` is 0). Integer only: x is solved by binary search on the
/// curve parameter (x is monotonic since x1, x2 are in 0..=1), then y is evaluated there.
pub fn ease(easing: &Easing, t: u32, duration: u32) -> i32 {
    if t >= duration {
        return ONE;
    }
    let x = t as i64 * ONE as i64 / duration as i64;
    let [x1, y1, x2, y2] = easing.0.map(q12);
    let (mut lo, mut hi) = (0i64, ONE as i64);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if bezier(x1, x2, mid) < x {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    bezier(y1, y2, lo) as i32
}

/// `a` to `b` at progress `p` (Q12, may overshoot), saturating.
pub fn lerp(a: i32, b: i32, p: i32) -> i32 {
    let v = a as i64 + (b as i64 - a as i64) * p as i64 / ONE as i64;
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// Progress `p` (Q12) as an alpha 0-255, clamped.
pub fn alpha(p: i32) -> u8 {
    (p.clamp(0, ONE) as u32 * 255 / ONE as u32) as u8
}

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

impl Pose {
    /// Entrance progress (Q12) of the item in visible slot `slot`, each slot starting `stagger_ms`
    /// after the one before; [`ONE`] without an entrance.
    pub fn entrance(&self, a: &Animation, slot: usize) -> i32 {
        let e = &a.entrance;
        if e.style == EntranceStyle::None {
            return ONE;
        }
        let delay = (slot as u64).saturating_mul(e.stagger_ms as u64);
        let t = (self.time_ms as u64).saturating_sub(delay).min(u32::MAX as u64) as u32;
        ease(&e.easing, t, e.duration_ms as u32)
    }

    /// Highlight glide progress (Q12) from `from` to the selected item.
    pub fn glide(&self, a: &Animation) -> i32 {
        ease(&a.highlight.easing, self.since_select_ms, a.highlight.duration_ms as u32)
    }

    /// Progress (Q12) of the selected icon growing to `icon_scale` (and the previous one shrinking).
    pub fn select(&self, a: &Animation) -> i32 {
        ease(&a.selected.easing, self.since_select_ms, a.selected.duration_ms as u32)
    }

    /// Highlight opacity factor (Q12) of the idle breathe: [`ONE`] at its fullest, down by
    /// `amount` percent at mid-period, smoothly.
    pub fn breathe(&self, a: &Animation) -> i32 {
        let i = &a.idle;
        if i.style == IdleStyle::None || i.amount == 0 {
            return ONE;
        }
        let period = (i.period_ms as u32).max(2);
        let phase = self.time_ms % period;
        let half = period / 2;
        let tri = if phase < half { phase * ONE as u32 / half } else { (period - phase) * ONE as u32 / (period - half) };
        let tri = tri.min(ONE as u32) as i64;
        let one = ONE as i64;
        let smooth = tri * tri * (3 * one - 2 * tri) / (one * one);
        (one - i.amount.min(100) as i64 * smooth / 100) as i32
    }

    /// Exit progress (Q12) while the exit animation plays (and after it, [`ONE`]); `None` before
    /// launch or without an exit animation.
    pub fn exit(&self, a: &Animation) -> Option<i32> {
        let t = self.exit_ms?;
        (a.exit.style != ExitStyle::None).then(|| ease(&a.exit.easing, t, a.exit.duration_ms as u32))
    }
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
        let a = &theme.animation;
        if clip || theme.background.effect.is_some() || (a.idle.style != IdleStyle::None && a.idle.amount > 0) {
            return true;
        }
        let p = self.pose(theme, now_ms);
        if let Some(t) = p.exit_ms {
            return a.exit.style != ExitStyle::None && t < a.exit.duration_ms as u32;
        }
        let e = &a.entrance;
        let entrance_end = e.duration_ms as u64 + (items.saturating_sub(1) as u64).saturating_mul(e.stagger_ms as u64);
        let entering = e.style != EntranceStyle::None && (p.time_ms as u64) < entrance_end;
        let gliding = self.from != self.selected && p.since_select_ms < a.highlight.duration_ms as u32;
        let scaling = a.selected.icon_scale != 100 && p.since_select_ms < a.selected.duration_ms as u32;
        entering || gliding || scaling
    }

    /// Whether the exit animation has finished (true at once without one).
    pub fn exit_done(&self, theme: &Theme, now_ms: u64) -> bool {
        let a = &theme.animation;
        if a.exit.style == ExitStyle::None {
            return true;
        }
        self.pose(theme, now_ms).exit_ms.is_some_and(|t| t >= a.exit.duration_ms as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::{Effect, EffectKind, EASINGS};
    use crate::theme::parse_theme;

    fn theme(edit: impl FnOnce(&mut serde_json::Value)) -> Theme {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/themes/basic/theme.json");
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        edit(&mut v);
        parse_theme(&v.to_string()).unwrap()
    }

    fn named(name: &str) -> Easing {
        Easing::parse(name).unwrap()
    }

    #[test]
    fn ease_endpoints() {
        for (name, _) in EASINGS {
            let e = named(name);
            assert_eq!(ease(&e, 0, 300), 0, "{name}");
            assert_eq!(ease(&e, 300, 300), ONE, "{name}");
            assert_eq!(ease(&e, 9999, 300), ONE, "{name}");
            assert_eq!(ease(&e, 0, 0), ONE, "{name}: no duration is done");
        }
    }

    #[test]
    fn linear_is_identity() {
        let e = named("linear");
        for t in 0..=1000 {
            let want = t as i32 * ONE / 1000;
            assert!((ease(&e, t, 1000) - want).abs() <= 3, "t {t}: {} vs {want}", ease(&e, t, 1000));
        }
    }

    /// Against the float reference (in tests only).
    #[test]
    fn matches_float_bezier() {
        fn reference(p: [i32; 4], x: f64) -> f64 {
            let [x1, y1, x2, y2] = p.map(|v| v as f64 / 1000.0);
            let b = |a: f64, c: f64, s: f64| 3.0 * a * (1.0 - s) * (1.0 - s) * s + 3.0 * c * (1.0 - s) * s * s + s * s * s;
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..60 {
                let m = (lo + hi) / 2.0;
                if b(x1, x2, m) < x {
                    lo = m
                } else {
                    hi = m
                }
            }
            b(y1, y2, lo)
        }
        for (name, p) in EASINGS.iter().chain([("custom", [100, -800, 900, 2500])].iter()) {
            for t in (0..1000).step_by(7) {
                let got = ease(&Easing(*p), t, 1000) as f64 / ONE as f64;
                let want = reference(*p, t as f64 / 1000.0);
                assert!((got - want).abs() < 0.01, "{name} t {t}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn overshoot_and_monotonic() {
        let back = named("ease-out-back");
        assert!((0..300).map(|t| ease(&back, t, 300)).max().unwrap() > ONE + 100, "ease-out-back overshoots");
        let out = named("ease-out-cubic");
        let v: Vec<i32> = (0..=300).map(|t| ease(&out, t, 300)).collect();
        assert!(v.windows(2).all(|w| w[0] <= w[1]));
        assert!(v[150] > ONE * 3 / 4, "ease-out is mostly done halfway");
    }

    #[test]
    fn lerp_and_alpha() {
        assert_eq!(lerp(10, 20, 0), 10);
        assert_eq!(lerp(10, 20, ONE), 20);
        assert_eq!(lerp(10, 20, ONE / 2), 15);
        assert_eq!(lerp(0, 100, ONE * 3 / 2), 150);
        assert_eq!(lerp(i32::MIN, i32::MAX, ONE * 4), i32::MAX);
        assert_eq!((alpha(-5), alpha(ONE), alpha(ONE * 2)), (0, 255, 255));
    }

    #[test]
    fn default_theme_is_never_busy() {
        let t = theme(|_| {});
        let mut a = Animator::new(0, 1000);
        assert!(!a.busy(&t, false, 4, 1000));
        a.select(2, 1100);
        assert!(!a.busy(&t, false, 4, 1100));
        assert!(a.exit_done(&t, 1100));
        a.launch(1200);
        assert!(!a.busy(&t, false, 4, 1200));
        assert!(a.exit_done(&t, 1200));
        // A clip or an effect animates forever.
        assert!(a.busy(&t, true, 4, 99_999));
        let fx = theme(|v| v["background"]["effect"] = serde_json::to_value(Effect { kind: EffectKind::Snow, speed: 100, density: 50, colors: vec![], seed: 0 }).unwrap());
        assert!(Animator::new(0, 0).busy(&fx, false, 4, 99_999));
    }

    #[test]
    fn busy_while_animating() {
        let t = theme(|v| {
            v["animation"] = serde_json::json!({
                "speed": 200,
                "entrance": { "style": "rise", "duration_ms": 300, "stagger_ms": 50 },
                "highlight": { "duration_ms": 200 },
                "selected": { "icon_scale": 120, "duration_ms": 100 },
                "exit": { "style": "fade", "duration_ms": 400 },
            })
        });
        let mut a = Animator::new(0, 0);
        // Entrance with 4 items: 300 + 3 * 50 = 450 theme ms = 225 real ms at speed 200.
        assert!(a.busy(&t, false, 4, 224));
        assert!(!a.busy(&t, false, 4, 226));
        assert!(a.busy(&t, false, 10, 226), "more items stagger longer");
        a.select(1, 1000);
        assert!(a.busy(&t, false, 4, 1099), "glide 200 theme ms");
        assert!(!a.busy(&t, false, 4, 1101));
        assert!(!a.exit_done(&t, 1101), "not launched");
        a.launch(2000);
        assert!(a.busy(&t, false, 4, 2199));
        assert!(!a.exit_done(&t, 2199));
        assert!(!a.busy(&t, false, 4, 2200));
        assert!(a.exit_done(&t, 2200));
        let breathe = theme(|v| v["animation"]["idle"] = serde_json::json!({ "style": "breathe" }));
        assert!(Animator::new(0, 0).busy(&breathe, false, 1, 1_000_000));
    }

    #[test]
    fn selected_scale_alone_is_busy() {
        let t = theme(|v| v["animation"]["selected"] = serde_json::json!({ "icon_scale": 150, "duration_ms": 100 }));
        let mut a = Animator::new(0, 0);
        assert!(a.busy(&t, false, 3, 50), "the first selected icon grows too");
        assert!(!a.busy(&t, false, 3, 100));
        a.select(1, 200);
        assert!(a.busy(&t, false, 3, 250));
        assert!(!a.busy(&t, false, 3, 300));
    }

    #[test]
    fn pose_progress() {
        let t = theme(|v| {
            v["animation"] = serde_json::json!({
                "entrance": { "style": "fade", "duration_ms": 100, "stagger_ms": 50, "easing": "linear" },
                "idle": { "style": "breathe", "period_ms": 1000, "amount": 40 },
                "exit": { "style": "zoom", "duration_ms": 100, "easing": "linear" },
            })
        });
        let a = &t.animation;
        let p = Pose { time_ms: 100, ..Pose::default() };
        assert_eq!(p.entrance(a, 0), ONE);
        assert!((p.entrance(a, 1) - ONE / 2).abs() <= 3);
        assert_eq!(p.entrance(a, 2), 0);
        assert_eq!(p.entrance(a, usize::MAX), 0);
        assert_eq!(Pose::default().breathe(a), ONE);
        assert_eq!(Pose { time_ms: 500, ..Pose::default() }.breathe(a), ONE - ONE * 40 / 100);
        assert_eq!(Pose { time_ms: 1000, ..Pose::default() }.breathe(a), ONE);
        assert_eq!(p.exit(a), None);
        assert_eq!(Pose { exit_ms: Some(100), ..p }.exit(a), Some(ONE));
        let off = Animation::default();
        assert_eq!((p.entrance(&off, 3), p.breathe(&off), Pose { exit_ms: Some(1), ..p }.exit(&off)), (ONE, ONE, None));
    }
}
