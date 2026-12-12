//! The themed menu: loads `\EFI\nova-boot\theme\theme.json` and its files
//! and draws the menu with `nova-render` in graphics mode.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use nova_core::entries::MenuEntry;
use nova_core::menu::Menu;
use nova_core::text::decode_text;
use nova_render::assets::{Assets, Unread};
use nova_render::canvas::Canvas;
use nova_render::scene::{Frame, MenuView, ViewEntry};
use nova_render::theme::{
    parse_theme, Problem, Rgb, Theme, MAX_FONT_BYTES, MAX_IMAGE_BYTES, MAX_THEME_BYTES,
};
use uefi::proto::console::serial::Serial;
use uefi::{boot, Handle};

use crate::fs;
use crate::gfx::Gfx;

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
    let read = |name: &str| match fs::read_limited(own, &file_path(name), max) {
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

/// The menu drawn with a loaded theme. The background is scaled once here;
/// each [`draw`](Self::draw) only renders the frame and copies it out.
pub struct Screen {
    theme: Theme,
    assets: Assets,
    frame: Frame,
    gfx: Gfx,
    out: Canvas,
    entries: Vec<ViewEntry>,
    /// Whether the frame drawn since the last [`leave`](Self::leave) (or
    /// since start) was reported on the serial port.
    reported: bool,
    /// Time-stamp counter ticks per millisecond, for the frame time in the
    /// serial report; 0 when the counter could not be calibrated.
    ticks_per_ms: u64,
    /// Ticks [`Screen::new`] took for [`Frame::new`] (scaling the
    /// background, drawing the panel) and a first unseen frame.
    prepare_ticks: u64,
}

impl Screen {
    pub fn new(theme: Theme, mut assets: Assets, gfx: Gfx, entries: &[MenuEntry]) -> Screen {
        let (w, h) = gfx.size();
        let start = rdtsc();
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
        let view = MenuView { entries: &entries, selected: 0, countdown: None, pose: None, clock: None };
        frame.render(&theme, &assets, &view, &mut out);
        let prepare_ticks = rdtsc().wrapping_sub(start);
        Screen { theme, assets, frame, gfx, out, entries, reported: false, ticks_per_ms: ticks_per_ms(), prepare_ticks }
    }

    /// Draws the menu as `menu` stands. Returns `false` if the frame could
    /// not be shown (graphics mode lost). The first frame shown after start
    /// or [`leave`](Self::leave) is reported on the serial port (not the
    /// screen), with how long rendering and copying it out took, so tests know
    /// when it is on screen.
    pub fn draw(&mut self, menu: &Menu) -> bool {
        let start = rdtsc();
        let view = MenuView { entries: &self.entries, selected: menu.selected, countdown: menu.countdown, pose: None, clock: None };
        self.frame.render(&self.theme, &self.assets, &view, &mut self.out);
        let rendered = rdtsc();
        if !self.gfx.blit(&self.out) {
            return false;
        }
        if !self.reported {
            let end = rdtsc();
            let ms = |ticks: u64| ticks.checked_div(self.ticks_per_ms).unwrap_or(0);
            let (w, h) = self.gfx.size();
            serial_log(&format!(
                "nova-boot: drew theme {w}x{h} selected {} (prepared in {} ms; render {} ms, copy {} ms)",
                menu.selected,
                ms(self.prepare_ticks),
                ms(rendered.wrapping_sub(start)),
                ms(end.wrapping_sub(rendered)),
            ));
            self.reported = true;
        }
        true
    }

    /// Blanks the screen before text mode takes over (starting an entry,
    /// showing an error); the next frame drawn is reported again.
    pub fn leave(&mut self) {
        self.gfx.clear();
        self.gfx.text_mode_used();
        self.reported = false;
    }
}

fn rdtsc() -> u64 {
    // SAFETY: RDTSC only reads the time-stamp counter, which every x86_64 CPU has.
    #[allow(unused_unsafe)]
    unsafe {
        core::arch::x86_64::_rdtsc()
    }
}

/// Time-stamp counter ticks in 1 ms, measured once against a 10 ms firmware stall.
fn ticks_per_ms() -> u64 {
    let start = rdtsc();
    boot::stall(core::time::Duration::from_millis(10));
    rdtsc().wrapping_sub(start) / 10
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
