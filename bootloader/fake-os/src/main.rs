//! Stand-in "operating system" for the QEMU tests.
//!
//! It prints `FAKE-OS STARTED: <load options>` so a test can see that it was
//! started and with which command line, echoes any key it reads during the
//! next 2 seconds (to check that the harness's key injection reaches the
//! guest), then shuts the VM down. If its load options contain `exit` it
//! instead switches the console to its widest text mode (as an OS loader
//! like a boot program that leaves the console changed) and returns `Status::SUCCESS` to the
//! app that started it.

#![no_std]
#![no_main]

use core::time::Duration;
use uefi::prelude::*;
use uefi::proto::console::text::Key;
use uefi::proto::loaded_image::{LoadOptionsError, LoadedImage};
use uefi::runtime::ResetType;
use uefi::println;

const WAIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(10);

#[entry]
fn main() -> Status {
    uefi::helpers::init().unwrap();
    let exit = print_started();
    echo_keys_for(WAIT);
    if exit {
        switch_to_widest_mode();
        return Status::SUCCESS;
    }
    runtime::reset(ResetType::SHUTDOWN, Status::SUCCESS, None);
    Status::SUCCESS
}

fn switch_to_widest_mode() {
    system::with_stdout(|out| {
        if let Some(mode) = out.modes().max_by_key(|m| m.columns()) {
            let (columns, rows) = (mode.columns(), mode.rows());
            if out.set_mode(mode).is_ok() {
                println!("FAKE-OS MODE: {columns}x{rows}");
            }
        }
    });
}

/// Prints the start marker; returns whether the load options ask to exit.
fn print_started() -> bool {
    let image = boot::open_protocol_exclusive::<LoadedImage>(boot::image_handle())
        .expect("LoadedImage protocol");
    match image.load_options_as_cstr16() {
        Ok(options) => {
            println!("FAKE-OS STARTED: {}", options);
            contains_word(options, "exit")
        }
        Err(LoadOptionsError::NotSet) => {
            println!("FAKE-OS STARTED: ");
            false
        }
        Err(_) => {
            println!("FAKE-OS STARTED: <non-text load options>");
            false
        }
    }
}

fn echo_keys_for(duration: Duration) {
    let polls = duration.as_millis() / POLL.as_millis();
    for _ in 0..polls {
        match system::with_stdin(|input| input.read_key()) {
            Ok(Some(Key::Special(scan))) => println!("FAKE-OS KEY: scan 0x{:02x}", scan.0),
            Ok(Some(Key::Printable(c))) => println!("FAKE-OS KEY: char 0x{:04x}", u16::from(c)),
            _ => {}
        }
        boot::stall(POLL);
    }
}

/// Whether the UCS-2 `text` contains the ASCII `word`.
fn contains_word(text: &uefi::CStr16, word: &str) -> bool {
    let units = text.as_slice();
    let word = word.as_bytes();
    units
        .windows(word.len())
        .any(|w| w.iter().zip(word).all(|(c, b)| u16::from(*c) == u16::from(*b)))
}
