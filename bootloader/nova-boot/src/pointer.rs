//! Mouse input: every Simple Pointer (relative mouse) and Absolute Pointer (tablet, touch) device
//! the firmware offers, polled without blocking once per frame. The position maths is
//! `nova_core::pointer::Cursor`, which is tested on the host.

use alloc::vec::Vec;
use nova_core::pointer::Cursor;
use uefi::boot::{self, ScopedProtocol};
use uefi::proto::console::pointer::{AbsolutePointer, Pointer};
use uefi::proto::usb::io::UsbIo;

use crate::fs;

/// Most devices of each kind opened; firmware offering more is not believed.
const MAX_DEVICES: usize = 16;

struct Relative {
    device: ScopedProtocol<Pointer>,
    down: bool,
}

struct Absolute {
    device: ScopedProtocol<AbsolutePointer>,
    down: bool,
    /// The last position it reported: a tablet that keeps reporting the same spot must not
    /// pull the pointer back from where a mouse moved it.
    last: Option<(u64, u64)>,
}

/// Most USB device handles asked to connect their drivers.
const MAX_USB: usize = 64;

/// Some firmware (OVMF, for one) connects only the USB devices the console needs, which leaves
/// mice and tablets without a driver and so without a pointer protocol. Connecting the drivers
/// of the USB devices that are already there starts them. Errors (already started, no driver)
/// are ignored.
fn connect_usb_devices() {
    for handle in boot::find_handles::<UsbIo>().unwrap_or_default().into_iter().take(MAX_USB) {
        let _ = boot::connect_controller(handle, &[], None, true);
    }
}

/// What one poll found.
#[derive(Debug, Default, Clone, Copy)]
pub struct Polled {
    pub moved: bool,
    /// The left button went down since the last poll.
    pub clicked: bool,
}

pub struct Pointers {
    relative: Vec<Relative>,
    absolute: Vec<Absolute>,
    cursor: Cursor,
}

impl Pointers {
    /// Opens every pointer device and resets it once (errors ignored) for a `w` x `h` screen.
    /// `None` when the firmware has none, so nothing about the menu changes.
    pub fn open(w: u32, h: u32) -> Option<Pointers> {
        connect_usb_devices();
        let mut relative = Vec::new();
        for handle in boot::find_handles::<Pointer>().unwrap_or_default().into_iter().take(MAX_DEVICES) {
            if let Ok(mut device) = fs::open::<Pointer>(handle) {
                let _ = device.reset(false);
                relative.push(Relative { device, down: false });
            }
        }
        let mut absolute = Vec::new();
        for handle in boot::find_handles::<AbsolutePointer>().unwrap_or_default().into_iter().take(MAX_DEVICES) {
            if let Ok(mut device) = fs::open::<AbsolutePointer>(handle) {
                let _ = device.reset(false);
                absolute.push(Absolute { device, down: false, last: None });
            }
        }
        if relative.is_empty() && absolute.is_empty() {
            return None;
        }
        Some(Pointers { relative, absolute, cursor: Cursor::new(w, h) })
    }

    /// How many relative and absolute devices are open.
    pub fn counts(&self) -> (usize, usize) {
        (self.relative.len(), self.absolute.len())
    }

    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }

    /// Reads every device once, never waiting.
    pub fn poll(&mut self, now: u64) -> Polled {
        let mut moved = false;
        for r in &mut self.relative {
            // Errors (a device unplugged, not ready) simply give no state.
            if let Ok(Some(state)) = r.device.read_state() {
                let mode = r.device.mode();
                moved |= self.cursor.relative(state.relative_movement_x, state.relative_movement_y, mode.resolution_x, mode.resolution_y, now);
                r.down = bool::from(state.left_button);
            }
        }
        for a in &mut self.absolute {
            if let Ok(Some(state)) = a.device.read_state() {
                let at = (state.current_x, state.current_y);
                if a.last != Some(at) {
                    a.last = Some(at);
                    let mode = a.device.mode();
                    moved |= self.cursor.absolute(
                        at,
                        (mode.absolute_min_x, mode.absolute_min_y),
                        (mode.absolute_max_x, mode.absolute_max_y),
                        now,
                    );
                }
                a.down = state.active_buttons & 1 != 0;
            }
        }
        let down = self.relative.iter().any(|r| r.down) || self.absolute.iter().any(|a| a.down);
        Polled { moved, clicked: self.cursor.press(down, now) }
    }
}
