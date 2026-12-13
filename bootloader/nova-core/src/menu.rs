use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Enter,
    /// Tab: the focus moves on (themed screen: menu, then each button).
    Tab,
    /// Shift+Tab: the focus moves back.
    BackTab,
    Escape,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Key(Key),
    SecondElapsed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Run(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub selected: usize,
    pub countdown: Option<u32>,
    len: usize,
    /// Entries per row as laid out on screen: Up and Down move this many, Left and Right one.
    columns: usize,
}

impl Menu {
    pub fn new(len: usize, default: usize, timeout: Option<u32>) -> Menu {
        Menu { selected: default.min(len.saturating_sub(1)), countdown: timeout, len, columns: 1 }
    }

    /// Entries per row as the screen lays them out (a grid); 1 (also for 0) for a list or row.
    pub fn set_columns(&mut self, columns: usize) {
        self.columns = columns.max(1);
    }

    /// The entry `back` before or `ahead` after the selected one; the selection stays when there is none.
    fn step(&mut self, back: usize, ahead: usize) {
        let next = if back > 0 { self.selected.checked_sub(back) } else { self.selected.checked_add(ahead) };
        if let Some(i) = next.filter(|&i| i < self.len) {
            self.selected = i;
        }
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        match ev {
            Event::SecondElapsed => match self.countdown {
                None => Outcome::Nothing,
                Some(secs) if secs <= 1 => Outcome::Run(self.selected),
                Some(secs) => {
                    self.countdown = Some(secs - 1);
                    Outcome::Redraw
                }
            },
            Event::Key(key) => {
                let had_countdown = self.countdown.is_some();
                self.stop_countdown();
                let last = self.len.saturating_sub(1);
                match key {
                    Key::Up => self.step(self.columns, 0),
                    Key::Down => self.step(0, self.columns),
                    Key::Left => self.step(1, 0),
                    Key::Right => self.step(0, 1),
                    Key::Home => self.selected = 0,
                    Key::End => self.selected = last,
                    Key::Enter if self.len > 0 => return Outcome::Run(self.selected),
                    Key::Enter => return Outcome::Nothing,
                    // Tab, Shift+Tab and Escape belong to the themed screen; here they only stop the countdown.
                    Key::Tab | Key::BackTab | Key::Escape | Key::Other => return if had_countdown { Outcome::Redraw } else { Outcome::Nothing },
                }
                Outcome::Redraw
            }
        }
    }

    pub fn stop_countdown(&mut self) {
        self.countdown = None;
    }
}

/// Most notices shown above the menu, so the entries stay on an 80x25 screen.
pub const MAX_NOTICES: usize = 5;

/// The notice lines to draw on a console `width` columns wide: at most
/// MAX_NOTICES of them, then a line counting the rest. Each line is cut to
/// `width - 1` characters (ending in "...") so none reaches the last column,
/// where some consoles wrap.
pub fn notice_lines(notices: &[String], width: usize) -> Vec<String> {
    let max = width.saturating_sub(1);
    let mut lines: Vec<String> = notices
        .iter()
        .take(MAX_NOTICES)
        .map(|n| fit(n, max))
        .collect();
    let rest = notices.len().saturating_sub(MAX_NOTICES);
    if rest > 0 {
        let noun = if rest == 1 { "problem" } else { "problems" };
        lines.push(fit(&format!("... and {rest} more {noun} in boot.conf"), max));
    }
    lines
}

/// `text` cut to at most `max` characters, ending in "..." when cut.
fn fit(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.into();
    }
    let keep = max.saturating_sub(3);
    let mut out: String = text.chars().take(keep).collect();
    out.extend("...".chars().take(max - keep));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn notices(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("line {i}: bad")).collect()
    }

    #[test]
    fn few_notices_are_shown_as_they_are() {
        assert_eq!(notice_lines(&notices(5), 80), notices(5));
        assert!(notice_lines(&[], 80).is_empty());
    }

    #[test]
    fn many_notices_are_cut_to_five_and_a_count() {
        let lines = notice_lines(&notices(20), 80);
        assert_eq!(lines.len(), MAX_NOTICES + 1);
        assert_eq!(lines[..5], notices(5)[..]);
        assert_eq!(lines[5], "... and 15 more problems in boot.conf");
    }

    #[test]
    fn six_notices_say_one_more() {
        let lines = notice_lines(&notices(6), 80);
        assert_eq!(lines[5], "... and 1 more problem in boot.conf");
    }

    #[test]
    fn long_notices_fit_the_width() {
        // The last column is left free: writing there wraps on some consoles.
        let long = format!("line 2: unknown section [{}", "x".repeat(200));
        let lines = notice_lines(&[long.clone(), "short".to_string()], 80);
        assert_eq!(lines[0].chars().count(), 79);
        assert!(lines[0].starts_with("line 2: unknown section [xxx"));
        assert!(lines[0].ends_with("..."));
        assert_eq!(lines[1], "short");
        let wide = "é".repeat(100);
        assert_eq!(notice_lines(&[wide], 40)[0].chars().count(), 39);
    }

    #[test]
    fn tiny_width_does_not_panic() {
        for width in 0..5 {
            let _ = notice_lines(&notices(20), width);
        }
    }

    #[test]
    fn countdown_boots_default() {
        let mut m = Menu::new(3, 1, Some(2));
        assert_eq!(m.handle(Event::SecondElapsed), Outcome::Redraw);
        assert_eq!(m.countdown, Some(1));
        assert_eq!(m.handle(Event::SecondElapsed), Outcome::Run(1));
    }

    #[test]
    fn zero_timeout_boots_at_once() {
        let mut m = Menu::new(3, 2, Some(0));
        assert_eq!(m.handle(Event::SecondElapsed), Outcome::Run(2));
    }

    #[test]
    fn any_key_stops_countdown() {
        let mut m = Menu::new(3, 0, Some(3));
        assert_eq!(m.handle(Event::Key(Key::Other)), Outcome::Redraw);
        assert_eq!(m.countdown, None);
        assert_eq!(m.handle(Event::SecondElapsed), Outcome::Nothing);
        assert_eq!(m.handle(Event::Key(Key::Other)), Outcome::Nothing);
    }

    #[test]
    fn up_down_clamp() {
        let mut m = Menu::new(3, 0, None);
        assert_eq!(m.handle(Event::Key(Key::Up)), Outcome::Redraw);
        assert_eq!(m.selected, 0);
        m.handle(Event::Key(Key::Down));
        m.handle(Event::Key(Key::Down));
        assert_eq!(m.handle(Event::Key(Key::Down)), Outcome::Redraw);
        assert_eq!(m.selected, 2);
        assert_eq!(m.handle(Event::Key(Key::Home)), Outcome::Redraw);
        assert_eq!(m.selected, 0);
        assert_eq!(m.handle(Event::Key(Key::End)), Outcome::Redraw);
        assert_eq!(m.selected, 2);
    }

    #[test]
    fn left_right_move_by_one() {
        let mut m = Menu::new(3, 0, None);
        assert_eq!(m.handle(Event::Key(Key::Left)), Outcome::Redraw);
        assert_eq!(m.selected, 0);
        m.handle(Event::Key(Key::Right));
        m.handle(Event::Key(Key::Right));
        m.handle(Event::Key(Key::Right));
        assert_eq!(m.selected, 2);
        m.handle(Event::Key(Key::Left));
        assert_eq!(m.selected, 1);
        // In a grid too.
        m.set_columns(3);
        m.handle(Event::Key(Key::Right));
        assert_eq!(m.selected, 2);
    }

    #[test]
    fn grid_up_down_move_a_row() {
        // 8 entries in rows of 3: 0 1 2 / 3 4 5 / 6 7.
        let mut m = Menu::new(8, 1, Some(5));
        m.set_columns(3);
        assert_eq!(m.handle(Event::Key(Key::Down)), Outcome::Redraw);
        assert_eq!((m.selected, m.countdown), (4, None));
        m.handle(Event::Key(Key::Down));
        assert_eq!(m.selected, 7);
        m.handle(Event::Key(Key::Down));
        assert_eq!(m.selected, 7, "no row below");
        m.handle(Event::Key(Key::Left));
        m.handle(Event::Key(Key::Left));
        m.handle(Event::Key(Key::Up));
        assert_eq!(m.selected, 2);
        m.handle(Event::Key(Key::Up));
        assert_eq!(m.selected, 2, "no row above");
        m.handle(Event::Key(Key::Down));
        m.handle(Event::Key(Key::Down));
        assert_eq!(m.selected, 5, "no entry below 5");
        // Back to one column (the text menu): Up and Down move by one again; 0 counts as 1.
        m.set_columns(0);
        m.handle(Event::Key(Key::Down));
        assert_eq!(m.selected, 6);
        m.handle(Event::Key(Key::Up));
        assert_eq!(m.selected, 5);
    }

    #[test]
    fn moving_stops_countdown() {
        let mut m = Menu::new(3, 0, Some(3));
        m.handle(Event::Key(Key::Down));
        assert_eq!(m.countdown, None);
        assert_eq!(m.handle(Event::SecondElapsed), Outcome::Nothing);
    }

    #[test]
    fn enter_runs_selected() {
        let mut m = Menu::new(3, 0, None);
        m.handle(Event::Key(Key::Down));
        assert_eq!(m.handle(Event::Key(Key::Enter)), Outcome::Run(1));
    }

    #[test]
    fn focus_keys_only_stop_the_countdown() {
        for key in [Key::Tab, Key::BackTab, Key::Escape] {
            let mut m = Menu::new(3, 1, Some(3));
            assert_eq!(m.handle(Event::Key(key)), Outcome::Redraw);
            assert_eq!((m.selected, m.countdown), (1, None));
            assert_eq!(m.handle(Event::Key(key)), Outcome::Nothing);
        }
    }

    #[test]
    fn no_timeout_waits() {
        let mut m = Menu::new(3, 0, None);
        for _ in 0..100 {
            assert_eq!(m.handle(Event::SecondElapsed), Outcome::Nothing);
        }
    }
}
