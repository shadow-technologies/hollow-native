// SPDX-License-Identifier: Apache-2.0

//! Spreading independent pieces of work (the types of a delta, the shards
//! of a type) over scoped threads, under a bound on the number of threads.
//!
//! Work is submitted largest first. A piece runs on a new scoped thread when
//! it is large enough to be worth one and a thread is free, and on the
//! submitting thread otherwise. Because a submission never waits for a free
//! thread, a piece of work may itself submit work and wait for it (a type
//! its shards) without deadlocking: Go's `workGroup` (`go/read/parallel.go`)
//! with the standard library's scoped threads, which need no pool and no
//! dependency, and outlive no call.

use std::panic;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, Scope, ScopedJoinHandle};

/// The work (records to rebuild) below which a piece runs on the thread
/// that submits it: starting a thread costs more than it saves. See
/// [`super::delta`] for how it was measured.
pub(super) const MIN_PARALLEL_WORK: u64 = 65_536;

/// The default bound on threads: the available parallelism, read once per
/// process (it may read cgroup files).
pub(super) fn default_threads() -> usize {
    static THREADS: OnceLock<usize> = OnceLock::new();
    *THREADS.get_or_init(|| thread::available_parallelism().map_or(1, |n| n.get()))
}

/// The threads work may use besides the calling one.
pub(super) struct Threads {
    spare: AtomicUsize,
}

impl Threads {
    /// At most `max` threads, the calling one included.
    pub(super) fn new(max: usize) -> Self {
        Threads {
            spare: AtomicUsize::new(max.saturating_sub(1)),
        }
    }

    /// Whether work of size `work` could run on a thread of its own: there
    /// is a spare thread and the work is large enough.
    pub(super) fn worth_spawning(&self, work: u64) -> bool {
        work >= MIN_PARALLEL_WORK && self.spare.load(Ordering::Relaxed) > 0
    }

    fn try_acquire(&self) -> bool {
        let mut n = self.spare.load(Ordering::Relaxed);
        while n > 0 {
            match self
                .spare
                .compare_exchange_weak(n, n - 1, Ordering::Acquire, Ordering::Relaxed)
            {
                Ok(_) => return true,
                Err(now) => n = now,
            }
        }
        false
    }

    /// Runs `f`, of size `work`, on a new thread of `scope` when it is
    /// large enough and a thread is free, and now on this thread otherwise.
    /// Without a scope everything runs on this thread.
    pub(super) fn run<'scope, 'env, T, F>(
        &'env self,
        scope: Option<&'scope Scope<'scope, 'env>>,
        work: u64,
        f: F,
    ) -> Task<'scope, T>
    where
        F: FnOnce() -> T + Send + 'scope,
        T: Send + 'scope,
    {
        match scope {
            Some(scope) if work >= MIN_PARALLEL_WORK && self.try_acquire() => {
                Task::Spawned(scope.spawn(move || {
                    // Given back when the work ends, a panic included.
                    let _release = Release(self);
                    f()
                }))
            }
            _ => Task::Done(f()),
        }
    }
}

impl Threads {
    /// Runs every job, each `(work, job)`, and returns their results in
    /// order: each as [`run`](Threads::run) runs it, except the last, which
    /// always runs on this thread, since this thread would otherwise only
    /// wait (a type of one shard never starts a thread for it).
    pub(super) fn run_all<'scope, 'env, T, F>(
        &'env self,
        scope: Option<&'scope Scope<'scope, 'env>>,
        jobs: Vec<(u64, F)>,
    ) -> Vec<T>
    where
        F: FnOnce() -> T + Send + 'scope,
        T: Send + 'scope,
    {
        let last = jobs.len().saturating_sub(1);
        let tasks: Vec<Task<'scope, T>> = jobs
            .into_iter()
            .enumerate()
            .map(|(i, (work, job))| {
                if i == last {
                    Task::Done(job())
                } else {
                    self.run(scope, work, job)
                }
            })
            .collect();
        tasks.into_iter().map(Task::join).collect()
    }
}

/// Gives a thread back to [`Threads`] when dropped.
struct Release<'a>(&'a Threads);

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.0.spare.fetch_add(1, Ordering::Release);
    }
}

/// Work submitted to [`Threads::run`]: done, or running on a thread.
pub(super) enum Task<'scope, T> {
    Done(T),
    Spawned(ScopedJoinHandle<'scope, T>),
}

impl<T> Task<'_, T> {
    /// The work's result, once it is done. A panic of the work is raised
    /// again here, on the waiting thread.
    pub(super) fn join(self) -> T {
        match self {
            Task::Done(value) => value,
            Task::Spawned(handle) => handle
                .join()
                .unwrap_or_else(|payload| panic::resume_unwind(payload)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// Nested submissions never exceed the bound and never deadlock, and
    /// every result comes back to its submitter.
    #[test]
    fn nested_work_stays_within_the_bound() {
        for max in [1, 2, 3, 8] {
            let threads = Threads::new(max);
            let running = AtomicUsize::new(1);
            let peak = AtomicUsize::new(1);
            let sum: u64 = thread::scope(|scope| {
                let outer: Vec<_> = (0..6u64)
                    .map(|i| {
                        let (running, peak, threads) = (&running, &peak, &threads);
                        threads.run(Some(scope), MIN_PARALLEL_WORK, move || {
                            let inner: Vec<_> = (0..4u64)
                                .map(|j| {
                                    threads.run(Some(scope), MIN_PARALLEL_WORK, move || {
                                        let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                                        peak.fetch_max(now, Ordering::SeqCst);
                                        thread::sleep(std::time::Duration::from_millis(1));
                                        running.fetch_sub(1, Ordering::SeqCst);
                                        i * 10 + j
                                    })
                                })
                                .collect();
                            inner.into_iter().map(Task::join).sum::<u64>()
                        })
                    })
                    .collect();
                outer.into_iter().map(Task::join).sum()
            });
            assert_eq!(
                sum,
                (0..6u64)
                    .map(|i| (0..4).map(|j| i * 10 + j).sum::<u64>())
                    .sum()
            );
            // The submitting threads count too: at most `max` run at once,
            // plus this one, which waits.
            assert!(peak.load(Ordering::SeqCst) <= max + 1, "max {max}");
            assert_eq!(threads.spare.load(Ordering::SeqCst), max - 1);
        }
    }

    /// Small work runs on the submitting thread, and a panic reaches the
    /// waiter and gives its thread back.
    #[test]
    fn small_work_inline_and_panics_propagate() {
        let threads = Threads::new(4);
        thread::scope(|scope| {
            let me = thread::current().id();
            let task = threads.run(Some(scope), 1, || thread::current().id());
            assert_eq!(task.join(), me);
            let task = threads.run(Some(scope), MIN_PARALLEL_WORK, || -> u32 { panic!("boom") });
            let caught = panic::catch_unwind(panic::AssertUnwindSafe(|| task.join()));
            assert!(caught.is_err());
        });
        assert_eq!(threads.spare.load(Ordering::SeqCst), 3);
    }
}
