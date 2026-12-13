//! The text-mode menu on the firmware console.

use alloc::string::String;
use nova_core::entries::MenuEntry;
use nova_core::menu::{notice_lines, Key, Menu};
use core::fmt::Write;
use core::time::Duration;
use uefi::boot;
use uefi::proto::console::text::{Color, InputEx, Key as UefiKey, ScanCode};
use uefi::{system, Handle};

use crate::fs;

const NORMAL: (Color, Color) = (Color::LightGray, Color::Black);
const SELECTED: (Color, Color) = (Color::Black, Color::LightGray);
const NOTICE: (Color, Color) = (Color::Yellow, Color::Black);
const ERROR: (Color, Color) = (Color::LightRed, Color::Black);

/// Clears the screen and draws notices (at most a few, each cut to the
/// screen width), entries and the countdown.
pub fn draw(entries: &[MenuEntry], menu: &Menu, notice: &[String]) {
    clear();
    print(NORMAL, "nova-boot\n\n");
    for line in notice_lines(notice, width()) {
        print(NOTICE, &line);
        print(NORMAL, "\n");
    }
    if !notice.is_empty() {
        print(NORMAL, "\n");
    }
    for (i, entry) in entries.iter().enumerate() {
        if i == menu.selected {
            print(SELECTED, "> ");
            print(SELECTED, &entry.title);
            print(SELECTED, " ");
        } else {
            print(NORMAL, "  ");
            print(NORMAL, &entry.title);
        }
        print(NORMAL, "\n");
    }
    print(NORMAL, "\n");
    if let (Some(secs), Some(entry)) = (menu.countdown, entries.get(menu.selected)) {
        print(
            NORMAL,
            &alloc::format!(
                "Starting {} in {secs} s. Press any key to stop.\n",
                entry.title
            ),
        );
    }
    print(NORMAL, "Up/Down to choose, Enter to start.\n");
}

/// Columns of the current text mode (80 if the firmware does not say).
fn width() -> usize {
    system::with_stdout(|out| out.current_mode().ok().flatten().map(|m| m.columns()))
        .filter(|&c| c > 0)
        .unwrap_or(80)
}

/// Shows `msg` on a cleared screen and waits for a key.
pub fn show_error(msg: &str) {
    clear();
    print(ERROR, msg);
    print(NORMAL, "\n\nPress any key to return to the menu.\n");
    // Drop keys typed before the message appeared (e.g. a repeated Enter).
    while poll_key().is_some() {}
    while poll_key().is_none() {
        boot::stall(Duration::from_millis(50));
    }
}

/// Resets the console to text mode 0 (graphics drawn behind its back may
/// have changed the screen mode) and clears it.
pub fn reset() {
    system::with_stdout(|out| {
        let _ = out.reset(false);
    });
}

pub fn clear() {
    system::with_stdout(|out| {
        let _ = out.set_color(NORMAL.0, NORMAL.1);
        let _ = out.clear();
    });
}

/// Returns the next key pressed, if any, without waiting. Read through the
/// console's InputEx when it has one, which tells Shift+Tab from Tab.
pub fn poll_key() -> Option<Key> {
    if let Some(mut input) = stdin_handle().and_then(|h| fs::open::<InputEx>(h).ok()) {
        let data = input.read_key().ok()??;
        let shift = data.key_state.key_shift_state.is_some_and(|s| s.bits() & SHIFT_BITS != 0);
        let partial = match data.key {
            UefiKey::Printable(c) => u16::from(c) == 0,
            UefiKey::Special(code) => code == ScanCode::NULL,
        };
        if !partial {
            return Some(to_key(data.key, shift));
        }
        // A partial keystroke (only a shift state; some firmware keeps
        // returning it): read the plain way instead, so keys still arrive.
    }
    let key = system::with_stdin(|input| input.read_key()).ok()??;
    Some(to_key(key, false))
}

fn to_key(key: UefiKey, shift: bool) -> Key {
    match key {
        UefiKey::Special(ScanCode::UP) => Key::Up,
        UefiKey::Special(ScanCode::DOWN) => Key::Down,
        UefiKey::Special(ScanCode::LEFT) => Key::Left,
        UefiKey::Special(ScanCode::RIGHT) => Key::Right,
        UefiKey::Special(ScanCode::HOME) => Key::Home,
        UefiKey::Special(ScanCode::END) => Key::End,
        UefiKey::Special(ScanCode::ESCAPE) => Key::Escape,
        UefiKey::Printable(c) if u16::from(c) == u16::from(b'\r') => Key::Enter,
        UefiKey::Printable(c) if u16::from(c) == u16::from(b'\t') => if shift { Key::BackTab } else { Key::Tab },
        _ => Key::Other,
    }
}

/// The console input handle from the system table (on EDK2 and AMI the
/// ConSplitter's, which joins every keyboard).
fn stdin_handle() -> Option<Handle> {
    let st = uefi::table::system_table_raw()?;
    // SAFETY: the firmware keeps the system table valid while boot services run.
    let raw = unsafe { st.as_ref() }.stdin_handle;
    // SAFETY: a handle from the system table is a valid handle or null.
    unsafe { Handle::from_ptr(raw) }
}

/// The console output handle from the system table; on EDK2 and AMI the
/// ConSplitter's, whose graphics output draws on every connected screen.
pub fn stdout_handle() -> Option<Handle> {
    let st = uefi::table::system_table_raw()?;
    // SAFETY: as in stdin_handle.
    let raw = unsafe { st.as_ref() }.stdout_handle;
    // SAFETY: as in stdin_handle.
    unsafe { Handle::from_ptr(raw) }
}

/// Most waiting keys read in one go; a held key keeps repeating.
const MAX_DRAIN: usize = 64;

/// The escape hatch: whether a key was pressed or Shift is held at startup.
/// Every waiting key is read and dropped. Shift alone is only seen where the
/// firmware already reports partial keystrokes (turning that on would also
/// set Num/Caps/Scroll Lock), so in practice any key held or tapped counts.
pub fn skip_requested() -> bool {
    let mut skip = false;
    if let Some(mut input) = stdin_handle().and_then(|h| fs::open::<InputEx>(h).ok()) {
        for _ in 0..MAX_DRAIN {
            let Ok(Some(data)) = input.read_key() else { break };
            let shift = data
                .key_state
                .key_shift_state
                .is_some_and(|s| s.bits() & SHIFT_BITS != 0);
            let real_key = match data.key {
                UefiKey::Printable(c) => u16::from(c) != 0,
                UefiKey::Special(code) => code != ScanCode::NULL,
            };
            skip |= shift || real_key;
            if !real_key {
                // A partial keystroke (state only); the next read returns it again.
                break;
            }
        }
    }
    for _ in 0..MAX_DRAIN {
        if poll_key().is_none() {
            break;
        }
        skip = true;
    }
    skip
}

/// EFI_RIGHT_SHIFT_PRESSED | EFI_LEFT_SHIFT_PRESSED.
const SHIFT_BITS: u32 = 0x3;

/// Prints `text`, replacing what the UEFI console cannot show (characters
/// outside UCS-2, control characters other than newline) with `?`.
fn print(colors: (Color, Color), text: &str) {
    let text: String = text
        .chars()
        .map(|c| {
            if c == '\n' || (!c.is_control() && (c as u32) <= 0xFFFF) {
                c
            } else {
                '?'
            }
        })
        .collect();
    system::with_stdout(|out| {
        let _ = out.set_color(colors.0, colors.1);
        let _ = out.write_str(&text);
    });
}
