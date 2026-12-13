//! The themed menu: loads `\EFI\nova-boot\theme\theme.json` and its files
//! and draws the menu with `nova-render` in graphics mode.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use nova_core::entries::MenuEntry;
use nova_core::menu::Menu;
use nova_core::text::decode_text;
use nova_render::anim::Animator;
use nova_render::assets::{Assets, Unread};
use nova_render::canvas::Canvas;
use nova_render::motion::EntranceStyle;
use nova_render::scene::{hit_test, Focus, Frame, Hit, MenuView, ViewEntry};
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
const THEME_JSON: &str = "\\EFI\\nova-boot\\theme\\theme.json";

/// Whether our own volume has a theme to try.
pub fn present(own: Handle) -> bool {
    fs::exists(own, THEME_JSON)
}

/// Loads and checks the theme and every file it names. A missing icon or
/// background is only a problem in the list; `Err` (why the theme cannot be
/// used) when theme.json cannot be read or is invalid, or the menu's font did
/// not load.
pub fn try_load(own: Handle) -> Result<(Theme, Assets, Vec<Problem>), String> {
    let bytes = fs::read_limited(own, THEME_JSON, MAX_THEME_BYTES as u64).map_err(|e| match e {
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
    let read = |name: &str| match fs::read_limited(own, &file_path(name), if background.as_deref() == Some(name) { max.max(video) } else { max }) {
        Ok(bytes) => Ok(bytes),
        Err(fs::ReadError::TooBig { size, .. }) => Err(Unread::TooBig(size)),
        Err(fs::ReadError::Failed(_)) => Err(Unread::Missing),
    };
    let (assets, problems) = Assets::load_checked(&theme, &read);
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

/// `name` from theme.json (relative, `/` or `\`) as a path on the volume.
fn file_path(name: &str) -> String {
    format!("{THEME_DIR}{}", name.replace('/', "\\"))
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
    /// The mouse, when the theme allows it and the firmware has one.
    mouse: Option<Mouse>,
    /// Which part has the focus (the menu, or a button the pointer is over).
    focus: Focus,
    /// The exit animation is playing: no pointer is drawn.
    launching: bool,
}

/// The mouse pointer's devices and what it was over and showing at the last poll.
struct Mouse {
    pointers: Pointers,
    hover: Option<Hit>,
    shown: bool,
}

/// What the mouse did in one [`Screen::mouse`] poll.
#[derive(Debug, Default, Clone, Copy)]
pub struct MouseOutcome {
    /// The picture changed (pointer moved, hover changed, pointer hidden).
    pub redraw: bool,
    /// An entry was clicked.
    pub run: Option<usize>,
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

impl Screen {
    pub fn new(theme: Theme, mut assets: Assets, gfx: Gfx, entries: &[MenuEntry], selected: usize, clock: Clock) -> Screen {
        let (w, h) = gfx.size();
        let start = clock.now_us();
        let frame = Frame::new(&theme, &assets, w, h);
        // The frame holds the scaled background; the decoded image (up to
        // 3840x2160, 33 MB) is not needed again.
        assets.release_background(&theme);
        let entries: Vec<ViewEntry> = entries
            .iter()
            .map(|e| ViewEntry { title: e.title.clone(), icon: e.icon.clone() })
            .collect();
        let mut out = Canvas::new(0, 0, Rgb(0, 0, 0));
        // One frame drawn here, unseen, rasterises the glyphs the menu uses,
        // so the reported frame times are what every frame costs.
        let view = MenuView { entries: &entries, selected: 0, countdown: None, pose: None, clock: None, focus: Default::default(), hover: None, pointer: None };
        frame.render(&theme, &assets, &view, &mut out);
        let prepare_us = clock.now_us().saturating_sub(start);
        let clip = theme.background.image.as_deref().is_some_and(|name| assets.moves(name));
        let now = clock.now_ms();
        let mouse = Some(&theme.pointer).filter(|p| p.enabled).and_then(|_| Pointers::open(w, h)).map(|pointers| {
            let (rel, abs) = pointers.counts();
            serial_log(&format!("nova-boot: pointer: {rel} mouse, {abs} absolute device(s)"));
            Mouse { pointers, hover: None, shown: false }
        });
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
            mouse,
            focus: Focus::Menu,
            launching: false,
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
    /// does); over a button gives it the focus; a left click runs the entry or presses the
    /// button. Does nothing without a mouse.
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
        let hit = hit_test(&self.theme, w, h, self.entries.len(), menu.selected, x, y);
        out.redraw = true;
        m.hover = hit;
        let mut woke = false;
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
        if polled.clicked {
            match hit {
                Some(Hit::Entry(i)) => {
                    menu.selected = i;
                    menu.stop_countdown();
                    out.run = Some(i);
                    woke = true;
                }
                Some(Hit::Button(i)) => self.press_button(i),
                None => {}
            }
        }
        if woke {
            self.key_pressed(now);
        }
        out
    }

    /// Presses button `index` of the theme's buttons (poweroff, restart, boot an entry...).
    /// Filled in by the buttons work; nothing happens until then.
    pub fn press_button(&mut self, _index: usize) {}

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
        self.animator.busy(&self.theme, self.clip, self.entries.len(), now)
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
        let (pointer, hover) = self.pointer_view(now);
        let view = MenuView { entries: &self.entries, selected: menu.selected, countdown: menu.countdown, pose: Some(&pose), clock, focus: self.focus, hover, pointer };
        self.frame.render(&self.theme, &self.assets, &view, &mut self.out);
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
