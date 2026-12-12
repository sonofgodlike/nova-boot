//! A monotonic clock in milliseconds and microseconds from the CPU's
//! time-stamp counter, calibrated against the firmware's stall.

use core::sync::atomic::{AtomicU64, Ordering};
use core::time::Duration;
use uefi::boot;

/// The clock reads this at start, so that "some time before the start"
/// (an entrance skipped to its end) is still a valid time.
const START_MS: u64 = 60_000;
const CALIBRATION_RUNS: u32 = 3;
const CALIBRATION_MS: u64 = 10;

/// Microseconds waited through [`Clock::wait`], the clock when the counter
/// could not be calibrated.
static WAITED_US: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy)]
pub struct Clock {
    start: u64,
    /// Counter ticks in 1 ms; 0 when the counter does not move (then the
    /// clock only advances by what [`wait`](Self::wait) waited).
    ticks_per_ms: u64,
}

impl Clock {
    /// Measures the counter against a few 10 ms firmware stalls and keeps the
    /// shortest: a stall waits at least as long as asked, so the shortest is
    /// the closest.
    pub fn calibrate() -> Clock {
        let mut best = u64::MAX;
        for _ in 0..CALIBRATION_RUNS {
            let start = rdtsc();
            boot::stall(Duration::from_millis(CALIBRATION_MS));
            best = best.min(rdtsc().wrapping_sub(start));
        }
        // A counter between 1 MHz and 100 GHz; anything else (a counter that stands still or
        // jumped, a stall that did not wait) would make the countdown race or never end: then
        // the clock only advances by what was waited, as before the counter was used.
        let tpm = best / CALIBRATION_MS;
        let ticks_per_ms = if (1_000..=100_000_000).contains(&tpm) { tpm } else { 0 };
        Clock { start: rdtsc(), ticks_per_ms }
    }

    pub fn now_us(&self) -> u64 {
        let waited = WAITED_US.load(Ordering::Relaxed);
        let since = match self.ticks_per_ms {
            0 => waited,
            tpm => (rdtsc().wrapping_sub(self.start) as u128 * 1000 / tpm as u128) as u64,
        };
        START_MS * 1000 + since
    }

    pub fn now_ms(&self) -> u64 {
        self.now_us() / 1000
    }

    /// Waits `ms` milliseconds (nothing for 0).
    pub fn wait(&self, ms: u64) {
        if ms > 0 {
            boot::stall(Duration::from_millis(ms));
            WAITED_US.fetch_add(ms * 1000, Ordering::Relaxed);
        }
    }
}

fn rdtsc() -> u64 {
    // SAFETY: RDTSC only reads the time-stamp counter, which every x86_64 CPU has.
    #[allow(unused_unsafe)]
    unsafe {
        core::arch::x86_64::_rdtsc()
    }
}
