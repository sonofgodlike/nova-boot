//! Spreading work over the CPU's cores. The bootloader gives a [`Parallel`] that runs jobs on
//! every core through UEFI MP Services; tests and the app use [`Serial`].

/// Runs `jobs` independent jobs, numbered `0..jobs`, and returns when all are done.
/// A job must not allocate unless the implementation says it may (the bootloader's does, from
/// per-core arenas), and must never call UEFI services.
pub trait Parallel: Sync {
    /// How many jobs run at once (1 for [`Serial`]).
    fn workers(&self) -> usize;
    fn run(&self, jobs: usize, job: &(dyn Fn(usize) + Sync));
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
