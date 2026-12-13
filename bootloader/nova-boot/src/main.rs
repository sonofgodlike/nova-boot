//! nova-boot: reads `\EFI\nova-boot\boot.conf`, shows a menu and starts
//! the chosen entry. Whatever goes wrong, it comes back to the menu. The menu
//! is drawn with the theme in `\EFI\nova-boot\theme\` (or the one chosen
//! from `\EFI\nova-boot\themes\`) in graphics mode when that works, else as
//! text.

#![no_std]
#![no_main]

extern crate alloc;

mod arena;
mod actions;
mod clock;
mod console;
mod fs;
mod gfx;
mod launch;
mod pointer;
mod mp;
mod panic;
mod themed;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use nova_core::config::{parse_config, Config, EntryKind};
use nova_core::entries::{
    auto_boot_timeout, build_entries, default_index, Action, Found, MenuEntry, GRUB_PATH,
    WINDOWS_PATH,
};
use nova_core::menu::{Event, Menu, Outcome};
use nova_core::text::decode_text;
use uefi::prelude::*;
use uefi::runtime::ResetType;
use uefi::Handle;

use themed::{ButtonOutcome, KeyUse, Screen};

const CONFIG_PATH: &str = "\\EFI\\nova-boot\\boot.conf";
/// A bigger boot.conf is not read, so it cannot use up the firmware's memory.
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
/// How often keys are read while nothing moves.
const POLL_MS: u64 = 100;
/// One frame at 60 frames a second, while something moves.
const FRAME_MS: u64 = 16;

#[entry]
fn main() -> Status {
    let _ = uefi::helpers::init();
    // The firmware's 5-minute watchdog would reset the PC while the menu waits.
    let _ = boot::set_watchdog_timer(0, 0x10000, None);

    let mut notices = Vec::new();
    let own = fs::own_volume();
    let config = match own {
        Some(volume) => load_config(volume, &mut notices),
        None => {
            notices.push("Could not tell which drive nova-boot was started from".into());
            parse_config("").0
        }
    };
    let found = Found {
        windows: fs::find(own, WINDOWS_PATH).is_some(),
        grub: fs::find(own, GRUB_PATH).is_some(),
    };
    let entries = build_entries(&config, found);
    let default = default_index(&config, &entries);
    // Never count down into "Firmware settings" or "Reboot" on their own.
    let timeout = auto_boot_timeout(&config, &entries, default);
    let mut menu = Menu::new(entries.len(), default, timeout);

    if menu.countdown == Some(0) {
        run(own, &entries[menu.selected]);
        menu.stop_countdown();
    }

    let clock = clock::Clock::calibrate();
    let mut screen = own.and_then(|volume| load_theme(volume, &entries, menu.selected, clock, &mut notices));
    // Up and Down move a whole row of a grid, as the themed screen lays it out.
    if let Some(s) = &screen {
        menu.set_columns(s.columns());
    }

    let mut redraw = true;
    let mut next_second = clock.now_ms() + 1000;
    loop {
        let frame_start = clock.now_ms();
        let mut run_now = None;
        // Every waiting key, before anything is drawn: keys never wait for an animation.
        let mut pressed = None;
        while let Some(key) = console::poll_key() {
            // The themed screen's theme list and buttons see keys first.
            let used = match &mut screen {
                Some(s) => {
                    s.key_pressed(frame_start);
                    s.handle_key(key)
                }
                None => KeyUse::Menu,
            };
            match used {
                KeyUse::Menu => {}
                KeyUse::Redraw => {
                    menu.stop_countdown();
                    redraw = true;
                    continue;
                }
                KeyUse::Press(outcome) => {
                    menu.stop_countdown();
                    redraw = true;
                    pressed = Some(outcome);
                    break;
                }
            }
            match menu.handle(Event::Key(key)) {
                Outcome::Nothing => {}
                Outcome::Redraw => redraw = true,
                Outcome::Run(i) => {
                    run_now = Some(i);
                    break;
                }
            }
        }
        // The mouse: hover selects; a click on an entry runs it, on a button presses it
        // as Enter does.
        if run_now.is_none() && pressed.is_none() {
            if let Some(s) = &mut screen {
                let m = s.mouse(&mut menu, frame_start);
                redraw |= m.redraw;
                run_now = m.run;
                if let Some(outcome) = m.press {
                    menu.stop_countdown();
                    pressed = Some(outcome);
                }
            }
        }
        if let (Some(outcome), Some(s)) = (pressed, &mut screen) {
            match outcome {
                ButtonOutcome::Nothing | ButtonOutcome::ShowThemeList => {}
                ButtonOutcome::PowerOff => actions::power_off(),
                ButtonOutcome::Restart => actions::restart(),
                ButtonOutcome::Firmware => {
                    if let Err(msg) = actions::reboot_to_firmware() {
                        s.show_notice(msg);
                    }
                }
                ButtonOutcome::Run(i) => {
                    menu.selected = i;
                    run_now = Some(i);
                }
                ButtonOutcome::SwitchTheme(name) => {
                    if let Some(volume) = own {
                        switch_theme(s, volume, &name, menu.selected);
                        menu.set_columns(s.columns());
                    }
                    // Loading took a while: start the next frame at the time it is now.
                    next_second = clock.now_ms() + 1000;
                    continue;
                }
            }
        }
        // The countdown follows the clock, however long frames take.
        let mut whole = false;
        while run_now.is_none() && frame_start >= next_second {
            next_second += 1000;
            // The themed screen is redrawn (and copied whole) every second,
            // in case something else drew over it.
            whole = screen.is_some();
            redraw |= whole;
            match menu.handle(Event::SecondElapsed) {
                Outcome::Nothing => {}
                Outcome::Redraw => redraw = true,
                Outcome::Run(i) => run_now = Some(i),
            }
        }
        if let Some(i) = run_now {
            if let Some(s) = &mut screen {
                s.select(menu.selected, frame_start);
                play_exit(s, &menu, clock);
                s.leave();
                // Back to a text mode the console knows, for messages.
                console::reset();
            }
            run(own, &entries[i]);
            menu.stop_countdown();
            if let Some(s) = &mut screen {
                s.restart(menu.selected, clock.now_ms());
            }
            redraw = true;
            next_second = clock.now_ms() + 1000;
            continue;
        }

        let mut busy = false;
        if let Some(s) = &mut screen {
            s.select(menu.selected, frame_start);
            match s.tick(&menu, frame_start, redraw, whole) {
                Some(b) => busy = b,
                None => {
                    // Graphics are gone: say so and use the text menu from now on.
                    screen = None;
                    // The text menu is a list.
                    menu.set_columns(1);
                    console::reset();
                    notices.insert(0, "Theme not used: graphics mode lost".into());
                    redraw = true;
                }
            }
        }
        if screen.is_none() && redraw {
            console::draw(&entries, &menu, &notices);
        }
        redraw = false;
        if busy {
            // 60 frames a second at most; a slow frame is simply followed by the next.
            let spent = clock.now_ms().saturating_sub(frame_start);
            clock.wait(FRAME_MS.saturating_sub(spent));
        } else {
            clock.wait(screen.as_ref().map_or(POLL_MS, |s| s.idle_ms(POLL_MS)));
        }
    }
}

/// Plays the exit animation until it ends or a key is pressed.
fn play_exit(s: &mut Screen, menu: &Menu, clock: clock::Clock) {
    let start = clock.now_ms();
    s.launch(start);
    if s.exit_done(start) {
        return;
    }
    let mut frames = 0;
    loop {
        let now = clock.now_ms();
        if console::poll_key().is_some() {
            themed::serial_log(&format!("nova-boot: exit animation skipped after {} ms", now.saturating_sub(start)));
            return;
        }
        if s.exit_done(now) {
            themed::serial_log(&format!("nova-boot: exit animation played: {frames} frames in {} ms", now.saturating_sub(start)));
            return;
        }
        if s.tick(menu, now, true, false).is_none() {
            return;
        }
        frames += 1;
        clock.wait(FRAME_MS.saturating_sub(clock.now_ms().saturating_sub(now)));
    }
}

/// Loads a theme and opens graphics mode: the one chosen last (kept in the
/// `NovaTheme` variable), else the default `theme\`, else the first in
/// `themes\`. A theme that cannot be used is passed over with a notice. If
/// none can, or a key held at startup asks to skip them, says why in a
/// notice and returns `None` (the text menu).
fn load_theme(volume: Handle, entries: &[MenuEntry], selected: usize, clock: clock::Clock, notices: &mut Vec<String>) -> Option<Screen> {
    let themes = themed::list_themes(volume);
    let chosen = actions::chosen_theme().unwrap_or_default();
    if themes.is_empty() {
        if !chosen.is_empty() {
            notices.insert(0, format!("Theme {} not found", themed::quoted(&chosen)));
        }
        return None;
    }
    if console::skip_requested() {
        notices.insert(0, "Theme skipped (key held at startup)".into());
        return None;
    }
    let mut order: Vec<&str> = Vec::new();
    if themes.contains(&chosen) {
        order.push(&chosen);
    } else if !chosen.is_empty() {
        notices.insert(0, format!("Theme {} not found, using another", themed::quoted(&chosen)));
    }
    for name in themes.iter().take(2) {
        if !order.contains(&name.as_str()) {
            order.push(name);
        }
    }
    let mut passed_over = None;
    for name in order {
        match themed::try_load(volume, name) {
            Ok((theme, assets, problems)) => {
                let Some(gfx) = gfx::open() else {
                    notices.insert(0, "Theme not used: graphics mode could not be opened".into());
                    return None;
                };
                // The themed screen has no place for notices; the serial port gets them.
                for p in &problems {
                    themed::serial_log(&format!("nova-boot: theme: {}: {}", p.path, p.message));
                }
                for n in notices.iter() {
                    themed::serial_log(&format!("nova-boot: {n}"));
                }
                let mut screen = Screen::new(theme, assets, gfx, entries, selected, clock, name.into(), themes.clone());
                themed::serial_log(&format!("nova-boot: using theme {}", themed::quoted(name)));
                if let Some(why) = passed_over {
                    screen.show_notice(why);
                }
                return Some(screen);
            }
            Err(why) => {
                let why = format!("Theme {} not used: {why}", themed::quoted(name));
                notices.insert(0, why.clone());
                passed_over.get_or_insert(why);
            }
        }
    }
    None
}

/// Loads theme `name` in place of the one `s` shows and remembers it for the
/// next start; if it cannot be used, keeps the current one and says why.
fn switch_theme(s: &mut Screen, volume: Handle, name: &str, selected: usize) {
    match themed::try_load(volume, name) {
        Ok((theme, assets, problems)) => {
            for p in &problems {
                themed::serial_log(&format!("nova-boot: theme: {}: {}", p.path, p.message));
            }
            s.switch_theme(theme, assets, name.into(), selected);
            themed::serial_log(&format!("nova-boot: switched to theme {}", themed::quoted(name)));
            if let Err(why) = actions::remember_theme(name) {
                s.show_notice(format!("Theme {} is used, but {why}", themed::quoted(name)));
            }
        }
        Err(why) => s.show_notice(format!("Theme {} not used: {why}", themed::quoted(name))),
    }
}

/// Reads and parses boot.conf; every problem becomes a notice, never a stop.
fn load_config(volume: Handle, notices: &mut Vec<String>) -> Config {
    let empty = || parse_config("").0;
    if !fs::exists(volume, CONFIG_PATH) {
        notices.push("No boot.conf found".into());
        return empty();
    }
    let bytes = match fs::read_limited(volume, CONFIG_PATH, MAX_CONFIG_BYTES) {
        Ok(bytes) => bytes,
        Err(e) => {
            notices.push(format!("boot.conf could not be read: {e}"));
            return empty();
        }
    };
    let Some(text) = decode_text(&bytes) else {
        notices.push("boot.conf could not be read: not UTF-8 or UTF-16".into());
        return empty();
    };
    let (config, errors) = parse_config(&text);
    notices.extend(
        errors
            .iter()
            .map(|e| format!("line {}: {}", e.line, e.message)),
    );
    config
}

/// Runs a menu entry. Returns only if it could not start or exited.
fn run(own: Option<Handle>, entry: &MenuEntry) {
    match &entry.action {
        Action::Boot(kind) => {
            console::clear();
            let result = match kind {
                EntryKind::Efi { path, options } => launch::start_efi(own, path, options),
                EntryKind::Linux {
                    kernel,
                    initrd,
                    options,
                } => launch::start_linux(own, kernel, initrd, options),
            };
            match result {
                Ok(()) => console::show_error(&format!("{} exited", entry.title)),
                Err(e) => console::show_error(&format!("Could not start {}: {e}", entry.title)),
            }
        }
        Action::Reboot => runtime::reset(ResetType::COLD, Status::SUCCESS, None),
        Action::FirmwareSetup => {
            if let Err(msg) = actions::reboot_to_firmware() {
                console::show_error(&msg);
            }
        }
    }
}
