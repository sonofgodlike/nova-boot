//! Read-only hardware probe for a real PC.
//!
//! Prints the firmware vendor and revision, every graphics mode (marking the
//! current one and whether 1600x900 is offered), how many Simple Pointer and
//! Absolute Pointer devices exist, then shows live pointer input for 15
//! seconds and finally restarts the machine after a key press.
//!
//! It never writes variables or files and never changes the graphics mode.
//! Protocols are opened non-exclusively (`GetProtocol`) so firmware drivers
//! stay connected; an exclusive open of the console's GOP can blank the screen.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::time::Duration;
use uefi::boot::{self, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol};
use uefi::prelude::*;
use uefi::println;
use uefi::proto::console::gop::GraphicsOutput;
use uefi::proto::console::pointer::{AbsolutePointer, Pointer};
use uefi::proto::ProtocolPointer;
use uefi::runtime::ResetType;
use uefi::system;

const WATCH_SECONDS: u64 = 15;
const POLL: Duration = Duration::from_millis(20);
const REPORT_EVERY_POLLS: u64 = 12; // about 250 ms
const WANTED: (usize, usize) = (1600, 900);

/// Most pointer lines printed during the watch, so the summary is the only thing
/// that matters on a small console.
const MAX_POINTER_LINES: usize = 20;

/// What the probe found, for the closing summary screen.
#[derive(Default)]
struct Findings {
    /// One per graphics handle that could be opened.
    graphics: Vec<Gop>,
    simple_handles: usize,
    absolute_handles: usize,
    saw_movement: bool,
    saw_click: bool,
}

/// What one graphics handle (GOP) offers.
struct Gop {
    current: (usize, usize),
    wanted_offered: bool,
    /// Every resolution offered, in firmware order, without repeats.
    modes: Vec<(usize, usize)>,
}

/// Most lines of modes per GOP on the summary, so it stays on one 80x25 screen.
const MAX_MODE_LINES: usize = 5;

#[entry]
fn main() -> Status {
    uefi::helpers::init().unwrap();
    println!("nova-boot hardware probe (read-only)");
    println!();

    let mut findings = Findings::default();
    report_graphics(&mut findings);
    println!();
    report_pointers(&mut findings);

    print_summary(&findings);
    println!();
    println!("Press any key to restart.");
    drain_keys();
    while !key_pressed() {
        boot::stall(Duration::from_millis(50));
    }
    runtime::reset(ResetType::COLD, Status::SUCCESS, None);
    Status::SUCCESS
}

/// Clears the screen and prints the key results, including each GOP's modes
/// (fits 80x25 with up to two GOPs).
fn print_summary(f: &Findings) {
    let _ = system::with_stdout(|out| out.clear());
    println!("=== Probe summary (photograph this screen) ===");
    println!(
        "Firmware: {} revision {:#x}",
        system::firmware_vendor(),
        system::firmware_revision()
    );
    if f.graphics.is_empty() {
        println!("Graphics: none found");
    }
    let width = console_width();
    for (n, gop) in f.graphics.iter().enumerate() {
        let (w, h) = gop.current;
        println!(
            "Graphics #{n}: current {w}x{h}, {}x{} offered: {}",
            WANTED.0,
            WANTED.1,
            if gop.wanted_offered { "yes" } else { "no" }
        );
        for line in mode_lines(&gop.modes, width) {
            println!("{line}");
        }
    }
    println!("Simple Pointer handles: {}", f.simple_handles);
    println!("Absolute Pointer handles: {}", f.absolute_handles);
    println!(
        "Mouse movement seen: {}",
        if f.saw_movement { "yes" } else { "no" }
    );
    println!(
        "Mouse click seen: {}",
        if f.saw_click { "yes" } else { "no" }
    );
}

/// Columns of the current text mode (80 if the firmware does not say).
fn console_width() -> usize {
    system::with_stdout(|out| out.current_mode().ok().flatten().map(|m| m.columns()))
        .filter(|&c| c > 0)
        .unwrap_or(80)
}

/// `Modes: 640x480 800x600 ...` wrapped to `width - 1` columns (the last
/// column wraps on some consoles), continuation lines indented under the
/// first mode, at most MAX_MODE_LINES lines ending in `(+N more)` if cut.
fn mode_lines(modes: &[(usize, usize)], width: usize) -> Vec<String> {
    const PREFIX: &str = "Modes:";
    let max = width.saturating_sub(1).max(PREFIX.len() + 20);
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::from(PREFIX);
    for (i, (w, h)) in modes.iter().enumerate() {
        let item = format!(" {w}x{h}");
        // Keep room for " (+NNN more)" on the last allowed line, unless this
        // is the last mode.
        let last_line = lines.len() + 1 == MAX_MODE_LINES;
        let room = if last_line && i + 1 < modes.len() { max - 12 } else { max };
        if line.len() + item.len() > room {
            if last_line {
                line.push_str(&format!(" (+{} more)", modes.len() - i));
                lines.push(line);
                return lines;
            }
            lines.push(line);
            line = " ".repeat(PREFIX.len());
        }
        line.push_str(&item);
    }
    if modes.is_empty() {
        line.push_str(" none");
    }
    lines.push(line);
    lines
}

/// Opens a protocol on `handle` without taking it away from anyone else.
fn open_shared<P: ProtocolPointer + ?Sized>(handle: Handle) -> Option<ScopedProtocol<P>> {
    // SAFETY: GetProtocol opens non-exclusively; the probe only reads through
    // the protocol and does not outlive the firmware's handle.
    unsafe {
        boot::open_protocol::<P>(
            OpenProtocolParams {
                handle,
                agent: boot::image_handle(),
                controller: None,
            },
            OpenProtocolAttributes::GetProtocol,
        )
    }
    .ok()
}

fn handles_of<P: ProtocolPointer + ?Sized>() -> Vec<Handle> {
    boot::find_handles::<P>().unwrap_or_default()
}

fn report_graphics(findings: &mut Findings) {
    let handles = handles_of::<GraphicsOutput>();
    println!("Graphics handles: {}", handles.len());
    if handles.is_empty() {
        println!("Graphics modes: none (no GOP)");
    }
    for (n, handle) in handles.iter().enumerate() {
        // A PC with two graphics cards has several GOPs; list each one.
        let Some(gop) = open_shared::<GraphicsOutput>(*handle) else {
            println!("Graphics #{n}: cannot be opened without disturbing the firmware");
            continue;
        };
        let current = gop.current_mode_info().resolution();
        println!("Graphics modes: (graphics #{n})");
        let mut has_wanted = false;
        let mut modes = Vec::new();
        for mode in gop.modes() {
            let (w, h) = mode.info().resolution();
            has_wanted |= (w, h) == WANTED;
            if !modes.contains(&(w, h)) {
                modes.push((w, h));
            }
            let mark = if (w, h) == current { "  <- current" } else { "" };
            println!("  {w}x{h}{mark}");
        }
        println!("Current mode: {}x{}", current.0, current.1);
        println!(
            "{}x{} offered: {}",
            WANTED.0,
            WANTED.1,
            if has_wanted { "yes" } else { "no" }
        );
        findings.graphics.push(Gop {
            current,
            wanted_offered: has_wanted,
            modes,
        });
    }
}

fn report_pointers(findings: &mut Findings) {
    let simple = handles_of::<Pointer>();
    let absolute = handles_of::<AbsolutePointer>();
    findings.simple_handles = simple.len();
    findings.absolute_handles = absolute.len();
    println!("Simple Pointer handles: {}", simple.len());
    println!("Absolute Pointer handles: {}", absolute.len());

    let mut simple: Vec<_> = simple
        .into_iter()
        .filter_map(open_shared::<Pointer>)
        .collect();
    let mut absolute: Vec<_> = absolute
        .into_iter()
        .filter_map(open_shared::<AbsolutePointer>)
        .collect();
    for (i, p) in simple.iter().enumerate() {
        let m = p.mode();
        println!("  simple #{i}: resolution {}x{}", m.resolution_x, m.resolution_y);
    }
    for (i, p) in absolute.iter().enumerate() {
        let m = p.mode();
        println!(
            "  absolute #{i}: x {}..{}, y {}..{}",
            m.absolute_min_x, m.absolute_max_x, m.absolute_min_y, m.absolute_max_y
        );
    }
    if simple.is_empty() && absolute.is_empty() {
        println!("No pointer devices to watch.");
    }

    println!("Move or click the mouse now ({WATCH_SECONDS} s).");
    let polls = WATCH_SECONDS * 1000 / POLL.as_millis() as u64;
    let mut lines = 0usize;
    let mut say = |text: core::fmt::Arguments| {
        if lines < MAX_POINTER_LINES {
            println!("{text}");
            lines += 1;
            if lines == MAX_POINTER_LINES {
                println!("  (more pointer lines not shown)");
            }
        }
    };
    let (mut dx, mut dy) = (0i64, 0i64);
    let mut last_buttons = [(false, false); 8];
    // Latest absolute state per device, and what was last printed.
    let mut latest: Vec<(u64, u64, u32)> = alloc::vec![(0, 0, 0); absolute.len()];
    let mut printed: Vec<(u64, u64, u32)> = alloc::vec![(u64::MAX, 0, 0); absolute.len()];
    for tick in 0..polls {
        let report_tick = tick % REPORT_EVERY_POLLS == 0;
        for (i, p) in simple.iter_mut().enumerate() {
            if let Ok(Some(s)) = p.read_state() {
                dx += i64::from(s.relative_movement_x);
                dy += i64::from(s.relative_movement_y);
                let buttons = (bool::from(s.left_button), bool::from(s.right_button));
                if let Some(last) = last_buttons.get_mut(i) {
                    if *last != buttons {
                        say(format_args!("  simple #{i}: left={} right={}", buttons.0, buttons.1));
                        findings.saw_click |= buttons.0 || buttons.1;
                        *last = buttons;
                    }
                }
            }
        }
        if report_tick && (dx != 0 || dy != 0) {
            say(format_args!("  simple: moved dx={dx} dy={dy}"));
            findings.saw_movement = true;
            (dx, dy) = (0, 0);
        }
        for (i, p) in absolute.iter_mut().enumerate() {
            // Always read and keep the newest state; a click between report
            // ticks is printed at once.
            if let Ok(Some(s)) = p.read_state() {
                latest[i] = (s.current_x, s.current_y, s.active_buttons);
            }
            let now = latest[i];
            let buttons_changed = now.2 != printed[i].2;
            let moved = (now.0, now.1) != (printed[i].0, printed[i].1);
            if buttons_changed || (report_tick && moved) {
                say(format_args!("  absolute #{i}: x={} y={} buttons={:#x}", now.0, now.1, now.2));
                findings.saw_click |= now.2 != 0;
                // The first sample is only a starting position, not movement.
                findings.saw_movement |= moved && printed[i].0 != u64::MAX;
                printed[i] = now;
            }
        }
        boot::stall(POLL);
    }
    println!("Pointer watch finished.");
}

fn key_pressed() -> bool {
    matches!(system::with_stdin(|input| input.read_key()), Ok(Some(_)))
}

fn drain_keys() {
    while key_pressed() {}
}
