//! Mouse input: every Simple Pointer (relative mouse) and Absolute Pointer (tablet, touch) device
//! the firmware offers, polled without blocking once per frame. The position maths is
//! `nova_core::pointer::Cursor`, which is tested on the host.

use alloc::vec::Vec;
use nova_core::pointer::Cursor;
use uefi::boot::{self, ScopedProtocol};
use uefi::Handle;
use uefi::proto::console::pointer::{AbsolutePointer, Pointer};
use uefi::proto::usb::io::UsbIo;

use crate::fs;

/// Most devices of each kind opened; firmware offering more is not believed.
const MAX_DEVICES: usize = 16;

/// How often the set of devices is checked against the firmware's (a mouse unplugged, a KVM
/// switched).
const RECHECK_MS: u64 = 500;

struct Relative {
    handle: Handle,
    /// The interface address when opened: a handle that was uninstalled and installed again
    /// (the same address, a new device) has another one.
    at: usize,
    device: ScopedProtocol<Pointer>,
    down: bool,
}

struct Absolute {
    handle: Handle,
    at: usize,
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
    checked_at: Option<u64>,
}

/// Opens `handle`'s protocol `P` (without taking it from its driver) and resets it.
fn open_reset<P: uefi::proto::ProtocolPointer + ?Sized>(handle: Handle, reset: impl FnOnce(&mut ScopedProtocol<P>)) -> Option<(ScopedProtocol<P>, usize)> {
    let mut device = fs::open::<P>(handle).ok()?;
    let at = (&*device as *const P).cast::<u8>() as usize;
    reset(&mut device);
    Some((device, at))
}

/// The interface address `handle` has now for `P`, if it still has the protocol. The probe is
/// not closed: GetProtocol keeps no record, and closing on a handle the firmware may have just
/// removed is not worth the risk.
fn current<P: uefi::proto::ProtocolPointer + ?Sized>(handle: Handle) -> Option<usize> {
    let probe = fs::open::<P>(handle).ok()?;
    let at = (&*probe as *const P).cast::<u8>() as usize;
    core::mem::forget(probe);
    Some(at)
}

impl Pointers {
    /// Opens every pointer device and resets it once (errors ignored) for a `w` x `h` screen.
    /// `None` when the firmware has none, so nothing about the menu changes.
    pub fn open(w: u32, h: u32) -> Option<Pointers> {
        connect_usb_devices();
        let mut relative = Vec::new();
        let mut absolute = Vec::new();
        sync_relative(&mut relative);
        sync_absolute(&mut absolute);
        if relative.is_empty() && absolute.is_empty() {
            return None;
        }
        Some(Pointers { relative, absolute, cursor: Cursor::new(w, h), checked_at: None })
    }

    /// How many relative and absolute devices are open.
    pub fn counts(&self) -> (usize, usize) {
        (self.relative.len(), self.absolute.len())
    }

    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }

    /// Drops devices whose handle no longer has the protocol (or has a new one), and opens ones
    /// that appeared, at most every [`RECHECK_MS`]. A dropped device is never read again: the
    /// firmware frees it when it uninstalls the protocol.
    fn recheck(&mut self, now: u64) {
        if self.checked_at.is_some_and(|at| now.saturating_sub(at) < RECHECK_MS) {
            return;
        }
        self.checked_at = Some(now);
        sync_relative(&mut self.relative);
        sync_absolute(&mut self.absolute);
    }

    /// Reads every device once, never waiting.
    pub fn poll(&mut self, now: u64) -> Polled {
        self.recheck(now);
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
                if a.last.is_none() && state.active_buttons & 1 != 0 {
                    // A touch on a touch screen: the first report is a tap.
                    self.cursor.reveal(now);
                }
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

/// Makes `list` the devices the firmware has now: keeps the ones whose handle still has the same
/// protocol, forgets (never touches again) the others, opens the new ones.
fn sync_relative(list: &mut Vec<Relative>) {
    let handles: Vec<Handle> = boot::find_handles::<Pointer>().unwrap_or_default().into_iter().take(MAX_DEVICES).collect();
    let old = core::mem::take(list);
    for r in old {
        if handles.contains(&r.handle) && current::<Pointer>(r.handle) == Some(r.at) {
            list.push(r);
        } else {
            core::mem::forget(r.device);
        }
    }
    for h in handles {
        if !list.iter().any(|r| r.handle == h) {
            if let Some((device, at)) = open_reset::<Pointer>(h, |d| {
                let _ = d.reset(false);
            }) {
                list.push(Relative { handle: h, at, device, down: false });
            }
        }
    }
}

fn sync_absolute(list: &mut Vec<Absolute>) {
    let handles: Vec<Handle> = boot::find_handles::<AbsolutePointer>().unwrap_or_default().into_iter().take(MAX_DEVICES).collect();
    let old = core::mem::take(list);
    for a in old {
        if handles.contains(&a.handle) && current::<AbsolutePointer>(a.handle) == Some(a.at) {
            list.push(a);
        } else {
            core::mem::forget(a.device);
        }
    }
    for h in handles {
        if !list.iter().any(|a| a.handle == h) {
            if let Some((device, at)) = open_reset::<AbsolutePointer>(h, |d| {
                let _ = d.reset(false);
            }) {
                list.push(Absolute { handle: h, at, device, down: false, last: None });
            }
        }
    }
}
