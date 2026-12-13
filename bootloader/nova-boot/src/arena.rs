//! The global allocator. On the bootstrap processor (BSP) it is UEFI's pool allocator, as
//! before. The other cores (APs) must never call UEFI: while [`crate::mp`] runs jobs on them,
//! each AP takes an arena reserved on the BSP and bump-allocates from it; freeing there does
//! nothing, and an AP's arena is emptied at the start of each job it takes (nothing a job
//! allocates outlives it: results go into buffers the BSP made). A full arena gives a null
//! pointer, and Rust's infallible allocations (`Vec`, `vec!`) panic on that; the panic handler
//! ([`crate::panic`]) then parks the AP, and [`crate::mp`]'s timeout gets the BSP going again. So work
//! that may need more than [`HEAP_BYTES`] must not be given to the APs (`job_memory_limit`).
//!
//! Which core is running is told by its local APIC id (CPUID), compared with the BSP's, recorded
//! at start. Outside a run only the BSP runs our code, so no CPUID is needed then. A run that
//! did not end (StartupAllAPs failed or timed out) is never ended: the arenas stay claimed and
//! cores keep being told apart, so an AP the firmware failed to stop never uses UEFI's pool.

use core::alloc::{GlobalAlloc, Layout};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use uefi::allocator::Allocator;

/// At most this many APs get an arena (and run jobs).
pub const MAX_ARENAS: usize = 7;
/// Each AP's own stack (the firmware's AP stacks can be as small as 32 KB).
pub const STACK_BYTES: usize = 1024 * 1024;
/// Each AP's heap, for one job at a time. Decoding a baseline 3840x540 video strip takes under
/// 1 MB, a progressive one about 12 MB (see nova-render's `tests/strip_memory.rs`).
pub const HEAP_BYTES: usize = 16 * 1024 * 1024;
/// One arena's memory: its stack, then its heap.
pub const ARENA_BYTES: usize = STACK_BYTES + HEAP_BYTES;

const NO_OWNER: u32 = u32::MAX;

struct Arena {
    /// Start of the arena's memory (0: none).
    base: AtomicUsize,
    /// Bytes of the heap used by the job running on it.
    used: AtomicUsize,
    /// APIC id of the AP that claimed it this run.
    owner: AtomicU32,
}

static ARENAS: [Arena; MAX_ARENAS] = [const { Arena { base: AtomicUsize::new(0), used: AtomicUsize::new(0), owner: AtomicU32::new(NO_OWNER) } }; MAX_ARENAS];
/// How many of [`ARENAS`] have memory.
static COUNT: AtomicUsize = AtomicUsize::new(0);
/// The next arena an AP claims in this run.
static NEXT: AtomicUsize = AtomicUsize::new(0);
/// Whether APs may be running our code.
static RUNNING: AtomicBool = AtomicBool::new(false);
static BSP_ID: AtomicU32 = AtomicU32::new(NO_OWNER);

/// This core's APIC id: the x2APIC id (CPUID leaf 0xB) when there is one, else the 8-bit id of
/// leaf 1.
pub fn cpu_id() -> u32 {
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    #[allow(unused_unsafe)]
    // SAFETY: CPUID exists on every x86_64 CPU and has no side effects.
    unsafe {
        if __cpuid(0).eax >= 0xb {
            let leaf = __cpuid_count(0xb, 0);
            if leaf.ebx & 0xffff != 0 {
                return leaf.edx;
            }
        }
        __cpuid(1).ebx >> 24
    }
}

/// Records the BSP's id; call on the BSP before any run.
pub fn record_bsp() {
    BSP_ID.store(cpu_id(), Ordering::SeqCst);
}

/// Whether this code runs on the BSP.
pub fn on_bsp() -> bool {
    !RUNNING.load(Ordering::Acquire) || cpu_id() == BSP_ID.load(Ordering::Relaxed)
}

/// Gives arena `i` the memory at `base` ([`ARENA_BYTES`], page aligned). BSP only, outside runs;
/// arenas are added in order.
pub fn add_arena(base: usize) -> bool {
    let i = COUNT.load(Ordering::Relaxed);
    if i >= MAX_ARENAS || RUNNING.load(Ordering::Relaxed) {
        return false;
    }
    ARENAS[i].base.store(base, Ordering::Relaxed);
    COUNT.store(i + 1, Ordering::Release);
    true
}

pub fn arenas() -> usize {
    COUNT.load(Ordering::Acquire)
}

fn reset() {
    for a in &ARENAS {
        a.used.store(0, Ordering::Relaxed);
        a.owner.store(NO_OWNER, Ordering::Relaxed);
    }
    NEXT.store(0, Ordering::Relaxed);
}

/// Before APs are started (BSP).
pub fn begin_run() {
    reset();
    RUNNING.store(true, Ordering::SeqCst);
}

/// After every AP has returned (BSP): everything allocated on the APs is gone.
pub fn end_run() {
    RUNNING.store(false, Ordering::SeqCst);
    reset();
}

/// On an AP, before each job: the jobs before it are done and nothing they allocated is used any
/// more, so the whole heap is this job's.
pub fn job_start() {
    let id = cpu_id();
    if let Some(a) = ARENAS[..arenas()].iter().find(|a| a.owner.load(Ordering::Acquire) == id) {
        a.used.store(0, Ordering::Relaxed);
    }
}

/// On an AP: claims an arena for this core for the run, and returns the top of its stack.
/// `None` when every arena is taken (the AP then takes no jobs).
pub fn claim() -> Option<usize> {
    let i = NEXT.fetch_add(1, Ordering::AcqRel);
    if i >= arenas() {
        return None;
    }
    ARENAS[i].owner.store(cpu_id(), Ordering::Release);
    Some(ARENAS[i].base.load(Ordering::Relaxed) + STACK_BYTES)
}

fn in_an_arena(p: usize) -> bool {
    ARENAS[..arenas()].iter().any(|a| {
        let base = a.base.load(Ordering::Relaxed);
        p >= base && p < base + ARENA_BYTES
    })
}

/// Bump allocation from this AP's arena.
fn arena_alloc(layout: Layout) -> *mut u8 {
    let id = cpu_id();
    let Some(a) = ARENAS[..arenas()].iter().find(|a| a.owner.load(Ordering::Acquire) == id) else { return ptr::null_mut() };
    let heap = a.base.load(Ordering::Relaxed) + STACK_BYTES;
    // Only this AP touches its arena during a run.
    let used = a.used.load(Ordering::Relaxed);
    let Some(start) = (heap + used).checked_next_multiple_of(layout.align()) else { return ptr::null_mut() };
    match start.checked_add(layout.size()) {
        Some(end) if end <= heap + HEAP_BYTES => {
            a.used.store(end - heap, Ordering::Relaxed);
            start as *mut u8
        }
        _ => ptr::null_mut(),
    }
}

pub struct NovaAllocator;

#[global_allocator]
static GLOBAL: NovaAllocator = NovaAllocator;

// SAFETY: on the BSP this is UEFI's allocator; on APs each arena block is handed out once, aligned
// and inside the arena, and lives until the job that allocated it returns (no job's allocation
// outlives it; see `job_start`).
unsafe impl GlobalAlloc for NovaAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if on_bsp() {
            // SAFETY: forwarded as is.
            unsafe { Allocator.alloc(layout) }
        } else {
            arena_alloc(layout)
        }
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        // Arena memory is freed all at once before the next job; an AP never frees UEFI memory
        // (it would be lost, not corrupted).
        if in_an_arena(p as usize) || !on_bsp() {
            return;
        }
        // SAFETY: `p` came from UEFI's allocator with `layout`.
        unsafe { Allocator.dealloc(p, layout) }
    }
}
