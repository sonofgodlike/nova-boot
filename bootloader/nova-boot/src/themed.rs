//! The themed menu: loads `\EFI\nova-boot\theme\theme.json` (or
//! `\EFI\nova-boot\themes\<name>\theme.json`) and its files and draws the
//! menu with `nova-render` in graphics mode, with the theme's buttons, the
//! keyboard focus moving between the menu and them, and the theme list.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use nova_core::entries::MenuEntry;
use nova_core::menu::{Key, Menu};
use nova_core::text::decode_text;
use nova_render::anim::Animator;
use nova_render::assets::{Assets, Unread};
use nova_render::canvas::Canvas;
use nova_render::motion::EntranceStyle;
use nova_render::scene::{hit_test, Focus, Frame, Hit, MenuView, ViewEntry};
use nova_render::themes::{next_name, shown_name, theme_names, MAX_SCANNED};
use nova_render::widgets::{self, Press};
use nova_render::theme::{
    parse_theme, Problem, Rgb, Theme, MAX_FONT_BYTES, MAX_IMAGE_BYTES, MAX_THEME_BYTES,
};
use uefi::proto::console::serial::Serial;
use uefi::{boot, runtime, Handle};

use crate::clock::Clock;
use crate::fs;
use crate::gfx::Gfx;
use crate::pointer::Pointers;

const THEME_DIR: &str = "\\EFI\\nova-boot\\theme\\";
const THEMES_DIR: &str = "\\EFI\\nova-boot\\themes\\";
/// How long a notice stays on the themed screen.
const NOTICE_MS: u64 = 4000;

/// The folder of theme `name` (`""`: the default theme), ending in `\`.
fn theme_dir(name: &str) -> String {
    if name.is_empty() {
        THEME_DIR.into()
    } else {
        format!("{THEMES_DIR}{name}\\")
    }
}

/// The themes on our own volume that have a theme.json: `""` for
/// `\EFI\nova-boot\theme\` first, then the folders of
/// `\EFI\nova-boot\themes\` (at most 32, sorted).
pub fn list_themes(own: Handle) -> Vec<String> {
    let found = fs::folders_in(own, THEMES_DIR.trim_end_matches('\\'), MAX_SCANNED);
    let default = fs::exists(own, &format!("{THEME_DIR}theme.json")).then(String::new);
    default
        .into_iter()
        .chain(theme_names(found).into_iter().filter(|n| fs::exists(own, &format!("{}theme.json", theme_dir(n)))))
        .collect()
}

/// `"name"` as notices say it.
pub fn quoted(name: &str) -> String {
    format!("\"{}\"", shown_name(name))
}

/// Loads and checks the theme and every file it names. A missing icon or
/// background is only a problem in the list; `Err` (why the theme cannot be
/// used) when theme.json cannot be read or is invalid, or the menu's font did
/// not load.
pub fn try_load(own: Handle, name: &str) -> Result<(Theme, Assets, Vec<Problem>), String> {
    let dir = theme_dir(name);
    let bytes = fs::read_limited(own, &format!("{dir}theme.json"), MAX_THEME_BYTES as u64).map_err(|e| match e {
        fs::ReadError::TooBig { .. } => format!("theme.json is {e}"),
        fs::ReadError::Failed(_) => format!("theme.json could not be read: {e}"),
    })?;
    let text = decode_text(&bytes).ok_or("theme.json could not be read: not UTF-8 or UTF-16")?;
    drop(bytes);
    let theme = parse_theme(&text).map_err(|p| format!("theme.json is not valid: {}", describe(&p)))?;
    // nova-render checks each kind's own limit; nothing bigger than the larger one is read.
    let max = MAX_IMAGE_BYTES.max(MAX_FONT_BYTES) as u64;
    let video = nova_render::video::MAX_VIDEO_BYTES as u64;
    let background = theme.background.image.clone();
    let read = |name: &str| match fs::read_limited(own, &file_path(&dir, name), if background.as_deref() == Some(name) { max.max(video) } else { max }) {
        Ok(bytes) => Ok(bytes),
        Err(fs::ReadError::TooBig { size, .. }) => Err(Unread::TooBig(size)),
        Err(fs::ReadError::Failed(_)) => Err(Unread::Missing),
    };
    let (mut assets, problems) = Assets::load_checked(&theme, &read);
    let parallel = crate::mp::parallel();
    assets.set_parallel(parallel);
    let video = background.as_deref().and_then(|name| assets.video(name));
    if let (Some(video), Some(limit)) = (video, parallel.job_memory_limit()) {
        if !video.ap_safe(limit) {
            serial_log("nova-boot: the video's strips are decoded on 1 core (not baseline JPEG, or too big for a core's memory)");
        }
    }
    if !assets.has_font(&theme.menu.font) {
        // Only the message: the notice is cut at the screen width.
        let why = match problems.iter().find(|p| p.path.starts_with("fonts")) {
            Some(p) => p.message.clone(),
            None => format!("font \"{}\" did not load", theme.menu.font),
        };
        return Err(format!("no usable font: {why}"));
    }
    Ok((theme, assets, problems))
}

/// `name` from theme.json (relative, `/` or `\`) as a path on the volume,
/// in theme folder `dir`.
fn file_path(dir: &str, name: &str) -> String {
    format!("{dir}{}", name.replace('/', "\\"))
}

/// The first problem, and how many more there are.
fn describe(problems: &[Problem]) -> String {
    let Some(first) = problems.first() else { return "unknown problem".into() };
    let mut text = if first.path.is_empty() {
        first.message.clone()
    } else {
        format!("{}: {}", first.path, first.message)
    };
    if problems.len() > 1 {
        text += &format!(" (and {} more)", problems.len() - 1);
    }
    text
}

/// The menu drawn with a loaded theme, and where its animations stand. The
/// background is scaled once here; each frame only renders and copies out
/// what changed.
pub struct Screen {
    theme: Theme,
    assets: Assets,
    frame: Frame,
    gfx: Gfx,
    out: Canvas,
    entries: Vec<ViewEntry>,
    clock: Clock,
    animator: Animator,
    /// Whether the background is an animated image.
    clip: bool,
    /// Whether the last frame drawn was still animating.
    animating: bool,
    /// Whether the frame drawn since the last [`leave`](Self::leave) (or
    /// since start) was reported on the serial port.
    reported: bool,
    /// The selection the last "settled" line named.
    settled_on: Option<usize>,
    /// Microseconds [`Screen::new`] took for [`Frame::new`] (scaling the
    /// background, drawing the panel) and a first unseen frame.
    prepare_us: u64,
    stats: Stats,
    /// Hour and minute for `{time}`, and when they were read.
    time: Option<(u8, u8)>,
    time_read_at: Option<u64>,
    /// The menu or the button that has the keyboard focus.
    focus: Focus,
    /// This theme's name (`""`: the default theme) and every theme on the
    /// drive, as [`list_themes`] gives them.
    name: String,
    themes: Vec<String>,
    /// While the theme list is open: the theme marked in it.
    list: Option<usize>,
    /// A message shown at the bottom, and until when.
    notice: Option<(String, u64)>,
    /// The mouse, when the theme allows it and the firmware has one.
    mouse: Option<Mouse>,
    /// The exit animation is playing: no pointer is drawn.
    launching: bool,
}

/// What a button asks for, from [`Screen::press_button`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ButtonOutcome {
    /// Nothing more to do (redraw: a notice may be showing).
    Nothing,
    PowerOff,
    Restart,
    /// Restart into the firmware settings.
    Firmware,
    /// Start the menu entry at this index.
    Run(usize),
    /// Load this theme instead.
    SwitchTheme(String),
    /// The theme list is open now (redraw).
    ShowThemeList,
}

/// What became of a key, from [`Screen::handle_key`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyUse {
    /// For the menu to handle.
    Menu,
    /// Used here; the screen changed.
    Redraw,
    /// A button was pressed.
    Press(ButtonOutcome),
}

/// The mouse pointer's devices and what it was over and showing at the last poll.
struct Mouse {
    pointers: Pointers,
    hover: Option<Hit>,
    shown: bool,
}

/// What the mouse did in one [`Screen::mouse`] poll.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MouseOutcome {
    /// The picture changed (pointer moved, hover changed, pointer hidden).
    pub redraw: bool,
    /// An entry was clicked.
    pub run: Option<usize>,
    /// A button was clicked (or a theme picked in the list): what it asks for, to be handled as
    /// when Enter presses a focused button.
    pub press: Option<ButtonOutcome>,
}

/// The loop stays at frame rate this long after the pointer last moved.
const POINTER_BUSY_MS: u64 = 120;
/// How often the mouse is polled while nothing moves (a click is short).
const MOUSE_POLL_MS: u64 = 30;

/// Frame times while animating, written to the serial port every
/// [`STATS_EVERY_MS`].
#[derive(Default)]
struct Stats {
    since_ms: u64,
    frames: u64,
    render_us: u64,
    copy_us: u64,
}

const STATS_EVERY_MS: u64 = 2000;

/// The mouse for a screen of `size`, when the theme has the pointer on and the firmware has a pointer device.
fn open_mouse(theme: &Theme, (w, h): (u32, u32)) -> Option<Mouse> {
    if !theme.pointer.enabled {
        return None;
    }
    let pointers = Pointers::open(w, h)?;
    let (rel, abs) = pointers.counts();
    serial_log(&format!("nova-boot: pointer: {rel} mouse, {abs} absolute device(s)"));
    Some(Mouse { pointers, hover: None, shown: false })
}

impl Screen {
    #[allow(clippy::too_many_arguments)]
    pub fn new(theme: Theme, mut assets: Assets, gfx: Gfx, entries: &[MenuEntry], selected: usize, clock: Clock, name: String, themes: Vec<String>) -> Screen {
        let entries: Vec<ViewEntry> = entries
            .iter()
            .map(|e| ViewEntry { title: e.title.clone(), icon: e.icon.clone() })
            .collect();
        let mut out = Canvas::new(0, 0, Rgb(0, 0, 0));
        let (frame, prepare_us) = prepare(&theme, &mut assets, gfx.size(), &entries, &mut out, clock);
        let clip = theme.background.image.as_deref().is_some_and(|name| assets.moves(name));
        let now = clock.now_ms();
        let mouse = open_mouse(&theme, gfx.size());
        Screen {
            theme,
            assets,
            frame,
            gfx,
            out,
            entries,
            clock,
            animator: Animator::new(selected, now),
            clip,
            animating: false,
            reported: false,
            settled_on: None,
            prepare_us,
            stats: Stats::default(),
            time: None,
            time_read_at: None,
            focus: Focus::Menu,
            name,
            themes,
            list: None,
            notice: None,
            mouse,
            launching: false,
        }
    }

    /// Uses `theme` (named `name`) from now on, as if the screen were made
    /// anew with it: the entrance plays again and the focus is on the menu.
    pub fn switch_theme(&mut self, theme: Theme, assets: Assets, name: String, selected: usize) {
        // The old theme's frame and files go before the new frame is made,
        // so both are not held at once.
        self.frame = Frame::new(&theme, &assets, 0, 0);
        self.assets = assets;
        self.theme = theme;
        let (frame, prepare_us) = prepare(&self.theme, &mut self.assets, self.gfx.size(), &self.entries, &mut self.out, self.clock);
        self.clip = self.theme.background.image.as_deref().is_some_and(|n| self.assets.moves(n));
        self.frame = frame;
        self.prepare_us = prepare_us;
        self.name = name;
        // The new theme may turn the pointer on or off.
        self.mouse = open_mouse(&self.theme, self.gfx.size());
        self.focus = Focus::Menu;
        self.list = None;
        self.notice = None;
        self.gfx.invalidate();
        self.restart(selected, self.clock.now_ms());
        self.reported = false;
    }

    /// Shows `text` at the bottom of the screen for a few seconds (and on
    /// the serial port).
    pub fn show_notice(&mut self, text: String) {
        serial_log(&format!("nova-boot: {text}"));
        self.notice = Some((text, self.clock.now_ms() + NOTICE_MS));
    }

    /// Handles a key for the theme list and the buttons: while the list is
    /// open it takes every key; Tab and Shift+Tab move the focus over the
    /// menu and the buttons; Enter presses the focused button; Escape gives
    /// the focus back to the menu. Other keys go to the menu, and give it
    /// the focus back.
    pub fn handle_key(&mut self, key: Key) -> KeyUse {
        if let Some(at) = self.list {
            let last = self.themes.len().saturating_sub(1);
            let to = match key {
                Key::Up | Key::Left | Key::BackTab => at.saturating_sub(1),
                Key::Down | Key::Right | Key::Tab => (at + 1).min(last),
                Key::Home => 0,
                Key::End => last,
                Key::Escape => {
                    self.list = None;
                    return KeyUse::Redraw;
                }
                Key::Enter => {
                    self.list = None;
                    return match self.themes.get(at) {
                        Some(name) if *name != self.name => KeyUse::Press(ButtonOutcome::SwitchTheme(name.clone())),
                        _ => KeyUse::Redraw,
                    };
                }
                Key::Other => at,
            };
            self.list = Some(to);
            return KeyUse::Redraw;
        }
        let buttons = self.theme.buttons.len();
        match (key, self.focus) {
            (Key::Tab, _) | (Key::BackTab, _) => {
                self.focus = widgets::next_focus(self.focus, buttons, key == Key::BackTab);
                KeyUse::Redraw
            }
            (Key::Enter, Focus::Button(i)) => KeyUse::Press(self.press_button(i)),
            (Key::Escape, Focus::Button(_)) => {
                self.focus = Focus::Menu;
                KeyUse::Redraw
            }
            (_, Focus::Button(_)) => {
                self.focus = Focus::Menu;
                KeyUse::Menu
            }
            _ => KeyUse::Menu,
        }
    }

    /// Presses button `i`: says what the bootloader must do. The theme list
    /// opens here; a button that cannot do anything shows a notice.
    pub fn press_button(&mut self, i: usize) -> ButtonOutcome {
        let Some(button) = self.theme.buttons.get(i) else { return ButtonOutcome::Nothing };
        serial_log(&format!("nova-boot: button {i} pressed"));
        match widgets::press(&button.action, &self.entries) {
            Press::Nothing => {
                let title = match &button.action {
                    nova_render::theme::ButtonAction::Boot { title } => title.clone(),
                    _ => String::new(),
                };
                self.show_notice(format!("No menu entry is called \"{title}\""));
                ButtonOutcome::Nothing
            }
            Press::PowerOff => ButtonOutcome::PowerOff,
            Press::Restart => ButtonOutcome::Restart,
            Press::Firmware => ButtonOutcome::Firmware,
            Press::Run(entry) => ButtonOutcome::Run(entry),
            Press::NextTheme => match next_name(&self.themes, &self.name) {
                Some(next) if next != self.name => ButtonOutcome::SwitchTheme(next.into()),
                _ => {
                    self.show_notice("There is no other theme on this drive".into());
                    ButtonOutcome::Nothing
                }
            },
            Press::ThemeList => {
                self.list = Some(self.themes.iter().position(|n| *n == self.name).unwrap_or(0));
                ButtonOutcome::ShowThemeList
            }
        }
    }

    /// How long to wait between polls while nothing moves: shorter with a mouse, so a click is
    /// not missed and the pointer starts moving quickly.
    pub fn idle_ms(&self, normal: u64) -> u64 {
        if self.mouse.is_some() {
            normal.min(MOUSE_POLL_MS)
        } else {
            normal
        }
    }

    /// Polls the mouse. Moving over an entry selects it (and stops the countdown, as a key
    /// does); over a button gives it the focus (the same focus Tab moves); a left click runs the
    /// entry, or presses the button exactly as Enter does on a focused button (`press`). While the
    /// theme list is open the mouse works on it: hover marks a name, a click picks it, a click
    /// outside closes it. Does nothing without a mouse.
    pub fn mouse(&mut self, menu: &mut Menu, now: u64) -> MouseOutcome {
        let mut out = MouseOutcome::default();
        let (w, h) = self.gfx.size();
        let Some(m) = &mut self.mouse else { return out };
        let polled = m.pointers.poll(now);
        let cursor = m.pointers.cursor();
        let (x, y) = (cursor.x, cursor.y);
        let visible = cursor.visible(now);
        if visible != m.shown {
            m.shown = visible;
            out.redraw = true;
        }
        if !(polled.moved || polled.clicked) {
            return out;
        }
        out.redraw = true;
        if let Some(at) = self.list {
            m.hover = None;
            let names: Vec<String> = self.themes.iter().map(|n| shown_name(n).into()).collect();
            let row = widgets::theme_list_row_at(&self.theme, &self.assets, w, h, &names, at, x, y);
            if let (true, Some(row)) = (polled.moved, row) {
                self.list = Some(row);
            }
            if polled.clicked {
                self.list = None;
                if let Some(name) = row.and_then(|i| self.themes.get(i)).filter(|n| **n != self.name) {
                    out.press = Some(ButtonOutcome::SwitchTheme(name.clone()));
                }
            }
            return out;
        }
        let hit = hit_test(&self.theme, w, h, self.entries.len(), menu.selected, x, y);
        m.hover = hit;
        let mut woke = false;
        if polled.moved {
            match hit {
                Some(Hit::Entry(i)) => {
                    self.focus = Focus::Menu;
                    if i != menu.selected {
                        menu.selected = i;
                        menu.stop_countdown();
                        woke = true;
                    }
                }
                Some(Hit::Button(i)) => self.focus = Focus::Button(i),
                None => {}
            }
        }
        if polled.clicked {
            match hit {
                Some(Hit::Entry(i)) => {
                    self.focus = Focus::Menu;
                    menu.selected = i;
                    menu.stop_countdown();
                    out.run = Some(i);
                    woke = true;
                }
                Some(Hit::Button(i)) => {
                    self.focus = Focus::Button(i);
                    out.press = Some(self.press_button(i));
                }
                None => {}
            }
        }
        if woke {
            self.key_pressed(now);
        }
        out
    }

    /// Whether the pointer moved so recently that frames should keep coming at full rate.
    fn pointer_moving(&self, now: u64) -> bool {
        self.mouse.as_ref().is_some_and(|m| m.pointers.cursor().active_within(now, POINTER_BUSY_MS))
    }

    /// The pointer's position and what it is over, while it is shown.
    fn pointer_view(&self, now: u64) -> (Option<(i32, i32)>, Option<Hit>) {
        match &self.mouse {
            Some(m) if !self.launching && m.pointers.cursor().visible(now) => (Some((m.pointers.cursor().x, m.pointers.cursor().y)), m.hover),
            _ => (None, None),
        }
    }

    /// Entries per row as the menu is laid out on this screen (grid columns that fit; 1 for a
    /// list or row), for Up and Down.
    pub fn columns(&self) -> usize {
        let (w, h) = self.gfx.size();
        nova_render::scene::menu_columns(&self.theme, w, h, self.entries.len())
    }

    /// Whether the picture is still changing on its own at `now`.
    pub fn busy(&self, now: u64) -> bool {
        self.animator.busy(&self.theme, self.clip, self.entries.len(), now) || self.notice.is_some()
    }

    /// Follows the menu's selection (the highlight glides from the old one).
    pub fn select(&mut self, index: usize, now: u64) {
        self.animator.select(index, now);
    }

    /// A key was pressed: an entrance still playing jumps to its end, so
    /// nobody waits for it.
    pub fn key_pressed(&mut self, now: u64) {
        let a = &self.theme.animation;
        let e = &a.entrance;
        if e.style == EntranceStyle::None {
            return;
        }
        let end = e.duration_ms as u64 + (self.entries.len().saturating_sub(1) as u64).saturating_mul(e.stagger_ms as u64);
        if (self.animator.pose(&self.theme, now).time_ms as u64) < end {
            // Real milliseconds that scale to at least `end` theme milliseconds.
            let speed = a.speed.max(1) as u64;
            self.animator.shown_at = now.saturating_sub((end * 100).div_ceil(speed));
            serial_log("nova-boot: entrance skipped");
        }
    }

    /// Starts the exit animation (see [`exit_done`](Self::exit_done)).
    pub fn launch(&mut self, now: u64) {
        self.animator.launch(now);
        self.launching = true;
    }

    /// Whether the exit animation has finished (at once without one).
    pub fn exit_done(&self, now: u64) -> bool {
        self.animator.exit_done(&self.theme, now)
    }

    /// The menu is shown again (after an entry returned): the entrance plays
    /// again.
    pub fn restart(&mut self, selected: usize, now: u64) {
        self.animator = Animator::new(selected, now);
        self.launching = false;
        if let Some(m) = &mut self.mouse {
            m.hover = None;
        }
        self.animating = false;
        self.settled_on = None;
    }

    /// Draws a frame if the picture changes on its own, `redraw` asks for one
    /// or the animation just ended. `whole` copies the whole frame to the
    /// screen, in case something else drew over it. Returns whether it is
    /// still animating, or `None` if the frame could not be shown (graphics
    /// mode lost).
    ///
    /// Serial lines: the first frame shown after start or
    /// [`leave`](Self::leave), with how long it took, so tests know it is on
    /// screen; "settled" when a frame that no longer animates shows a new
    /// selection or ends an animation; the average frame time every 2 s while
    /// animating.
    pub fn tick(&mut self, menu: &Menu, now: u64, redraw: bool, whole: bool) -> Option<bool> {
        let busy = self.busy(now);
        if !(busy || redraw || self.animating) {
            return Some(self.pointer_moving(now));
        }
        if whole {
            self.gfx.invalidate();
        }
        let started = self.clock.now_us();
        let pose = self.animator.pose(&self.theme, now);
        let clock = self.wall_clock(now);
        if self.notice.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.notice = None;
        }
        let (pointer, hover) = self.pointer_view(now);
        let view = MenuView { entries: &self.entries, selected: menu.selected, countdown: menu.countdown, pose: Some(&pose), clock, focus: self.focus, hover, pointer: None };
        self.frame.render(&self.theme, &self.assets, &view, &mut self.out);
        if let Some(at) = self.list {
            let names: Vec<String> = self.themes.iter().map(|n| shown_name(n).into()).collect();
            widgets::draw_theme_list(&mut self.out, &self.theme, &self.assets, &names, at);
        }
        if let Some((text, _)) = &self.notice {
            widgets::draw_notice(&mut self.out, &self.theme, &self.assets, text);
        }
        // The pointer is the last thing drawn, over the theme list and notice too.
        if let Some((px, py)) = pointer {
            nova_render::cursor::draw_pointer(&mut self.out, &self.theme.pointer, &self.assets, px, py);
        }
        let rendered = self.clock.now_us();
        if !self.gfx.present(&mut self.out) {
            return None;
        }
        let copied = self.clock.now_us();
        if !self.reported {
            let (w, h) = self.gfx.size();
            serial_log(&format!(
                "nova-boot: drew theme {w}x{h} selected {} (prepared in {} ms; render {} ms, copy {} ms)",
                menu.selected,
                self.prepare_us / 1000,
                rendered.saturating_sub(started) / 1000,
                copied.saturating_sub(rendered) / 1000,
            ));
            self.reported = true;
        }
        if busy {
            if !self.animating {
                self.stats = Stats { since_ms: now, ..Stats::default() };
            }
            let s = &mut self.stats;
            s.frames += 1;
            s.render_us += rendered.saturating_sub(started);
            s.copy_us += copied.saturating_sub(rendered);
            if now.saturating_sub(s.since_ms) >= STATS_EVERY_MS {
                let avg = |us: u64| ms_tenths(us / s.frames);
                serial_log(&format!(
                    "nova-boot: animating: {} frames in {} ms, average {} ms per frame (render {} ms, copy {} ms)",
                    s.frames,
                    now.saturating_sub(s.since_ms),
                    avg(s.render_us + s.copy_us),
                    avg(s.render_us),
                    avg(s.copy_us),
                ));
                self.stats = Stats { since_ms: now, ..Stats::default() };
            }
        } else if self.animating || self.settled_on != Some(menu.selected) {
            serial_log(&format!("nova-boot: settled, selected {}", menu.selected));
            self.settled_on = Some(menu.selected);
        }
        self.animating = busy;
        Some(busy || self.pointer_moving(now))
    }

    /// Hour and minute from the firmware's clock, read at most once a second;
    /// `None` if the firmware cannot say.
    fn wall_clock(&mut self, now: u64) -> Option<(u8, u8)> {
        if self.time_read_at.is_none_or(|at| now.saturating_sub(at) >= 1000) {
            self.time = runtime::get_time().ok().map(|t| (t.hour(), t.minute()));
            self.time_read_at = Some(now);
        }
        self.time
    }

    /// Blanks the screen before text mode takes over (starting an entry,
    /// showing an error); the next frame drawn is reported again and copied
    /// whole.
    pub fn leave(&mut self) {
        self.gfx.clear();
        self.gfx.text_mode_used();
        self.reported = false;
    }
}

/// Makes the frame for `theme` at `size` and draws one frame, unseen, into
/// `out` so the glyphs the menu uses are rasterised and the reported frame
/// times are what every frame costs; frees the decoded background, which the
/// frame now holds scaled. Returns the frame and the microseconds it took.
fn prepare(theme: &Theme, assets: &mut Assets, (w, h): (u32, u32), entries: &[ViewEntry], out: &mut Canvas, clock: Clock) -> (Frame, u64) {
    let start = clock.now_us();
    let frame = Frame::new(theme, assets, w, h);
    // The decoded image (up to 3840x2160, 33 MB) is not needed again.
    assets.release_background(theme);
    let view = MenuView { entries, selected: 0, countdown: None, pose: None, clock: None, focus: Focus::Menu, hover: None, pointer: None };
    frame.render(theme, assets, &view, out);
    (frame, clock.now_us().saturating_sub(start))
}

/// `us` as milliseconds with one decimal, like "12.3".
fn ms_tenths(us: u64) -> String {
    format!("{}.{}", us / 1000, us % 1000 / 100)
}

/// Writes `line` to the first serial port only, so it never draws over the
/// graphics. Silently does nothing without a serial port.
pub fn serial_log(line: &str) {
    let Some(handle) = boot::find_handles::<Serial>().ok().and_then(|h| h.first().copied()) else {
        return;
    };
    if let Ok(mut serial) = fs::open::<Serial>(handle) {
        let _ = serial.write(line.as_bytes());
        let _ = serial.write(b"\r\n");
    }
}
