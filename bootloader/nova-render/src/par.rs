//! Spreading work over the CPU's cores. The bootloader gives a [`Parallel`] that runs jobs on
//! every core through UEFI MP Services; tests and the app use [`Serial`].

use core::sync::atomic::{AtomicBool, Ordering};

/// Runs `jobs` independent jobs, numbered `0..jobs`, and returns when all are done.
/// A job must not allocate unless the implementation says it may (the bootloader's does, from
/// per-core arenas), and must never call UEFI services.
pub trait Parallel: Sync {
    /// How many jobs run at once (1 for [`Serial`]).
    fn workers(&self) -> usize;
    fn run(&self, jobs: usize, job: &(dyn Fn(usize) + Sync));
    /// The most a job may allocate, when jobs run where memory is limited (the bootloader's other
    /// cores have a fixed arena each, and running out there cannot be recovered). `None`: as much
    /// as this core may. Work that could need more runs on [`Serial`] instead.
    fn job_memory_limit(&self) -> Option<usize> {
        None
    }
}

/// Runs the jobs one after another on this core.
pub struct Serial;

impl Parallel for Serial {
    fn workers(&self) -> usize {
        1
    }
    fn run(&self, jobs: usize, job: &(dyn Fn(usize) + Sync)) {
        for i in 0..jobs {
            job(i);
        }
    }
}

/// Runs `job(i, part)` for each of `parts` through `par`, each part handed to exactly one job, so
/// jobs on different cores write to disjoint pieces of one buffer.
pub fn run_parts<T: Send>(par: &dyn Parallel, parts: alloc::vec::Vec<&mut [T]>, job: &(dyn Fn(usize, &mut [T]) + Sync)) {
    /// A part, and whether a job has it already.
    struct Slot<T> {
        ptr: *mut T,
        len: usize,
        taken: AtomicBool,
    }
    // SAFETY: each slot's slice is handed out once (`taken`), to one job, while `parts` (which it
    // borrows exclusively) outlives the run; sending `&mut [T]` across cores needs `T: Send`.
    unsafe impl<T: Send> Sync for Slot<T> {}
    let slots: alloc::vec::Vec<Slot<T>> = parts.into_iter().map(|p| Slot { ptr: p.as_mut_ptr(), len: p.len(), taken: AtomicBool::new(false) }).collect();
    par.run(slots.len(), &|i| {
        let Some(slot) = slots.get(i) else { return };
        if slot.taken.swap(true, Ordering::AcqRel) {
            return;
        }
        // SAFETY: see `Slot`; the parts are disjoint `&mut` slices borrowed for this call.
        let part = unsafe { core::slice::from_raw_parts_mut(slot.ptr, slot.len) };
        job(i, part);
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use core::sync::atomic::AtomicUsize;

    /// Runs the jobs backwards (to catch code that counts on the order) and counts them.
    pub struct Counting {
        pub workers: usize,
        pub runs: AtomicUsize,
        pub jobs: AtomicUsize,
        /// What [`Parallel::job_memory_limit`] says.
        pub limit: Option<usize>,
    }

    impl Counting {
        pub fn new(workers: usize) -> Counting {
            Counting { workers, runs: AtomicUsize::new(0), jobs: AtomicUsize::new(0), limit: None }
        }

        /// Like the bootloader's cores: each job may allocate at most `limit` bytes.
        pub fn limited(workers: usize, limit: usize) -> Counting {
            Counting { limit: Some(limit), ..Counting::new(workers) }
        }
    }

    impl Parallel for Counting {
        fn workers(&self) -> usize {
            self.workers
        }
        fn job_memory_limit(&self) -> Option<usize> {
            self.limit
        }
        fn run(&self, jobs: usize, job: &(dyn Fn(usize) + Sync)) {
            self.runs.fetch_add(1, Ordering::Relaxed);
            for i in (0..jobs).rev() {
                self.jobs.fetch_add(1, Ordering::Relaxed);
                job(i);
            }
        }
    }

    /// Runs every job twice: a part must still be given out only once.
    struct Twice;
    impl Parallel for Twice {
        fn workers(&self) -> usize {
            2
        }
        fn run(&self, jobs: usize, job: &(dyn Fn(usize) + Sync)) {
            for i in 0..jobs {
                job(i);
                job(i);
            }
        }
    }

    #[test]
    fn run_parts_gives_each_part_once() {
        let mut data = [0u32; 10];
        let (a, rest) = data.split_at_mut(3);
        let (b, c) = rest.split_at_mut(4);
        let counting = Counting::new(3);
        run_parts(&counting, alloc::vec![a, b, c], &|i, part| part.iter_mut().for_each(|v| *v += i as u32 + 1));
        assert_eq!(data, [1, 1, 1, 2, 2, 2, 2, 3, 3, 3]);
        assert_eq!(counting.jobs.load(Ordering::Relaxed), 3);
        let (a, b) = data.split_at_mut(5);
        run_parts(&Twice, alloc::vec![a, b], &|_, part| part.iter_mut().for_each(|v| *v += 10));
        assert_eq!(data, [11, 11, 11, 12, 12, 12, 12, 13, 13, 13]);
    }
}
