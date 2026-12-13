//! [`Parallel`] on the CPU's other cores, through UEFI MP Services (`StartupAllAPs`, blocking).
//!
//! Each run starts every AP; an AP claims an arena (its own stack and heap, see
//! [`crate::arena`]) and takes job numbers from an atomic counter until none are left. The BSP
//! waits inside the firmware meanwhile (in blocking mode it cannot run jobs: the non-blocking mode
//! is only noticed done by EDK2 on a 100 ms timer), then runs whatever jobs are left, e.g. all of
//! them when the start failed. Without MP Services, with fewer than two usable APs, or when
//! arenas cannot be reserved, everything runs on the BSP ([`Serial`]).
//!
//! APs never call UEFI: jobs only compute, and allocate from the arena (emptied before each
//! job). Work that may need more memory than an arena has is kept off the APs
//! ([`Parallel::job_memory_limit`]).
//!
//! A run has [`RUN_TIMEOUT`]. It is reached only when an AP is stuck, e.g. parked by the panic
//! handler after a job panicked. The firmware then stops the APs (PI: the procedure "is
//! terminated" on APs that did not finish), the MP path is marked broken and the BSP runs the
//! jobs left, and from then on everything. Jobs a stopped AP had taken are never finished: their
//! part of the output (a band of the frame, a video strip) shows whatever was half written,
//! for that one frame. The `Run` is leaked rather than freed then, and the arenas stay claimed,
//! in case firmware fails to stop an AP; but such an AP would still be running a job whose
//! closure the BSP has left, which nothing here can make safe.

use alloc::boxed::Box;
use alloc::format;
use core::ffi::c_void;
use core::sync::atomic::{fence, AtomicBool, AtomicPtr, AtomicUsize, Ordering};
use core::time::Duration;
use nova_render::par::{Parallel, Serial};
use uefi::boot::{self, AllocateType, MemoryType};
use uefi::proto::pi::mp::MpServices;

use crate::arena;
use crate::themed::serial_log;

/// How long the APs get for one run's jobs. A run (decoding a frame's video strips, or drawing
/// a frame's bands) takes milliseconds on real hardware.
const RUN_TIMEOUT: Duration = Duration::from_secs(2);

pub struct MpParallel {
    mp: *const MpServices,
    workers: usize,
    /// Set when a start failed: the BSP does everything from then on.
    broken: AtomicBool,
    /// Whether the first run on the APs was reported.
    reported: AtomicBool,
}

// SAFETY: `mp` is the firmware's protocol, used only on the BSP (checked in `run`).
unsafe impl Sync for MpParallel {}
unsafe impl Send for MpParallel {}

/// One run's jobs, shared with the APs.
struct Run<'a> {
    job: &'a (dyn Fn(usize) + Sync),
    jobs: usize,
    next: AtomicUsize,
    /// Jobs the APs ran.
    on_aps: AtomicUsize,
}

/// Runs jobs until none are left; returns how many it ran. On an AP, each job starts with an
/// empty arena.
fn take_jobs(run: &Run, on_ap: bool) -> usize {
    let mut done = 0;
    loop {
        let i = run.next.fetch_add(1, Ordering::AcqRel);
        if i >= run.jobs {
            return done;
        }
        if on_ap {
            arena::job_start();
        }
        (run.job)(i);
        done += 1;
    }
}

/// Runs on its own stack on an AP.
extern "efiapi" fn ap_work(arg: *mut c_void) {
    // SAFETY: `arg` is the BSP's `Run`, alive until StartupAllAPs returns (and leaked if it
    // timed out).
    let run = unsafe { &*(arg as *const Run) };
    let done = take_jobs(run, true);
    run.on_aps.fetch_add(done, Ordering::AcqRel);
}

/// What StartupAllAPs runs on each AP.
extern "efiapi" fn ap_main(arg: *mut c_void) {
    let Some(top) = arena::claim() else { return };
    // SAFETY: switches to this AP's own stack (16-byte aligned top, then the 32 bytes of shadow
    // space a win64 call needs), runs the jobs and switches back; r12 (kept by the callee) holds
    // the firmware's stack pointer meanwhile.
    unsafe {
        core::arch::asm!(
            "mov r12, rsp",
            "mov rsp, {top}",
            "sub rsp, 32",
            "call {work}",
            "mov rsp, r12",
            top = in(reg) top,
            work = sym ap_work,
            in("rcx") arg,
            out("r12") _,
            clobber_abi("efiapi"),
        );
    }
}

impl Parallel for MpParallel {
    fn workers(&self) -> usize {
        self.workers
    }

    fn job_memory_limit(&self) -> Option<usize> {
        Some(arena::HEAP_BYTES)
    }

    fn run(&self, jobs: usize, job: &(dyn Fn(usize) + Sync)) {
        // On the heap, so that it can be leaked if the APs do not all return.
        let run = Box::new(Run { job, jobs, next: AtomicUsize::new(0), on_aps: AtomicUsize::new(0) });
        let mut abandoned = false;
        // One job is not worth waking the APs; a job that runs jobs (never done) or a failed
        // start stays on this core.
        if jobs > 1 && !self.broken.load(Ordering::Relaxed) && arena::on_bsp() {
            arena::begin_run();
            // SAFETY: `mp` stays valid while boot services run, which they do while we draw.
            let started = unsafe { &*self.mp }.startup_all_aps(false, ap_main, &*run as *const Run as *mut c_void, None, Some(RUN_TIMEOUT));
            fence(Ordering::SeqCst);
            match started {
                Ok(()) => {
                    arena::end_run();
                    if !self.reported.swap(true, Ordering::Relaxed) {
                        serial_log(&format!("nova-boot: first run on the other cores: {} of {jobs} jobs", run.on_aps.load(Ordering::Acquire)));
                    }
                }
                Err(e) => {
                    // A timeout, or a start that failed (then no AP ran, but which is not
                    // certain): never start the APs again, and leave the run as it is (see
                    // the module comment).
                    abandoned = true;
                    self.broken.store(true, Ordering::Relaxed);
                    serial_log(&format!("nova-boot: MP services failed ({:?}, {} jobs done on the other cores); drawing on 1 core", e.status(), run.on_aps.load(Ordering::Acquire)));
                }
            }
        }
        // Whatever the APs did not take.
        take_jobs(&run, false);
        if abandoned {
            core::mem::forget(run);
        }
    }
}

static PARALLEL: AtomicPtr<MpParallel> = AtomicPtr::new(core::ptr::null_mut());
static TRIED: AtomicBool = AtomicBool::new(false);

/// The cores to draw with: every usable core the first time it works out, else [`Serial`].
/// Says which on the serial port (once).
pub fn parallel() -> &'static dyn Parallel {
    if !TRIED.swap(true, Ordering::Relaxed) {
        match start() {
            Ok(p) => {
                serial_log(&format!("nova-boot: drawing on {} cores (MP services)", p.workers));
                PARALLEL.store(Box::into_raw(Box::new(p)), Ordering::Release);
            }
            Err(why) => serial_log(&format!("nova-boot: drawing on 1 core: {why}")),
        }
    }
    let p = PARALLEL.load(Ordering::Acquire);
    if p.is_null() {
        &Serial
    } else {
        // SAFETY: leaked above, never freed.
        unsafe { &*p }
    }
}

fn start() -> Result<MpParallel, alloc::string::String> {
    arena::record_bsp();
    let handle = boot::get_handle_for_protocol::<MpServices>().map_err(|_| "no MP services")?;
    let mp = crate::fs::open::<MpServices>(handle).map_err(|_| "MP services cannot be opened")?;
    let count = mp.get_number_of_processors().map_err(|_| "MP services do not answer")?;
    let aps = count.enabled.saturating_sub(1);
    // With one AP, the BSP waiting would leave no gain.
    if aps < 2 {
        return Err(format!("{} processor(s) enabled", count.enabled));
    }
    let pages = arena::ARENA_BYTES / 4096;
    while arena::arenas() < aps.min(arena::MAX_ARENAS) {
        let Ok(memory) = boot::allocate_pages(AllocateType::AnyPages, MemoryType::LOADER_DATA, pages) else { break };
        if !arena::add_arena(memory.as_ptr() as usize) {
            break;
        }
    }
    let workers = arena::arenas();
    if workers < 2 {
        return Err("no memory for the other cores".into());
    }
    let ptr: *const MpServices = &*mp;
    // Used until the end: never closed.
    core::mem::forget(mp);
    Ok(MpParallel { mp: ptr, workers, broken: AtomicBool::new(false), reported: AtomicBool::new(false) })
}
