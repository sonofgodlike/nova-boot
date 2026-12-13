//! The panic handler, in place of the uefi crate's (feature `panic_handler`), which calls UEFI
//! services and so must never run on another core. On the BSP it does what uefi's does: print the
//! message, wait 10 seconds, then shut down. An AP (running a job, see [`crate::mp`]) is parked
//! touching nothing, until the BSP's StartupAllAPs times out and the firmware stops it.

use core::fmt::Write;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, Ordering};
use core::time::Duration;
use uefi::runtime::ResetType;
use uefi::Status;

use crate::arena;

/// Set by the first panic on the BSP: a panic while reporting one only waits and shuts down.
static PANICKED: AtomicBool = AtomicBool::new(false);

/// A message cut to a fixed buffer: reporting must not allocate (the panic may have come from
/// the allocator).
struct Line {
    buf: [u8; 512],
    len: usize,
}

impl Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for c in s.chars() {
            let mut utf8 = [0; 4];
            let bytes = c.encode_utf8(&mut utf8).as_bytes();
            if self.len + bytes.len() > self.buf.len() {
                break;
            }
            self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
            self.len += bytes.len();
        }
        Ok(())
    }
}

/// Parks this core for good: interrupts off, halted.
fn park() -> ! {
    loop {
        // SAFETY: `cli` and `hlt` touch no memory or stack.
        unsafe { core::arch::asm!("cli", "hlt", options(nomem, nostack)) };
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    if !arena::on_bsp() {
        park();
    }
    let Some(st) = uefi::table::system_table_raw() else { park() };
    // SAFETY: the system table is valid while nova-boot runs (set at entry).
    let st = unsafe { st.as_ref() };
    let boot_services = !st.boot_services.is_null();
    if !PANICKED.swap(true, Ordering::SeqCst) && boot_services {
        let mut line = Line { buf: [0; 512], len: 0 };
        let _ = write!(line, "[PANIC]: {info}");
        let text = core::str::from_utf8(&line.buf[..line.len]).unwrap_or("[PANIC]");
        crate::themed::serial_log(text);
        if !st.stdout.is_null() {
            uefi::system::with_stdout(|stdout| {
                let _ = writeln!(stdout, "{text}");
            });
        }
    }
    // Time to read the message.
    if boot_services {
        uefi::boot::stall(Duration::from_secs(10));
    }
    if !st.runtime_services.is_null() {
        uefi::runtime::reset(ResetType::SHUTDOWN, Status::ABORTED, None);
    }
    park()
}
