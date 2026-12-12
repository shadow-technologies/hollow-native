// SPDX-License-Identifier: Apache-2.0

//! Helpers shared by the crate's unit tests. The crate has no
//! dev-dependencies, so the pseudo-random generator is here.

/// A small deterministic pseudo-random generator (SplitMix64). Tests seed it
/// with a constant so that a failure reproduces.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Rng(seed)
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A value in `0..n`; `n` must not be zero.
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        // The modulo bias is irrelevant for tests.
        self.next_u64() % n
    }

    /// A value in `0..n` as a `usize`.
    pub(crate) fn index(&mut self, n: usize) -> usize {
        self.below(n as u64) as usize
    }

    /// True with probability `1 / n`.
    pub(crate) fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    pub(crate) fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.index(items.len())]
    }
}

/// Every proper prefix of `bytes`, shortest first.
pub(crate) fn proper_prefixes(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    (0..bytes.len()).map(move |n| &bytes[..n])
}

/// A copy of `bytes` with bit `bit` flipped.
pub(crate) fn flip_bit(bytes: &[u8], bit: usize) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[bit / 8] ^= 1 << (bit % 8);
    out
}

/// The CPU time the calling thread has used, in nanoseconds (Linux's
/// `/proc/thread-self/schedstat`); `None` elsewhere. For the measurements
/// the ignored tests take.
pub(crate) fn thread_cpu_ns() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    stat.split_whitespace().next()?.parse().ok()
}

/// The median and the minimum of `values`, which is not empty.
pub(crate) fn median_min(values: &mut [u64]) -> (u64, u64) {
    values.sort_unstable();
    (values[values.len() / 2], values[0])
}

/// The directory of the performance comparison's blobs
/// (`HOLLOW_PERF_DIR`), for the ignored measurement tests.
pub(crate) fn perf_dir() -> std::path::PathBuf {
    std::env::var_os("HOLLOW_PERF_DIR")
        .expect("set HOLLOW_PERF_DIR to the blobs of the performance dataset")
        .into()
}

/// The stack of the thread [`on_small_stack`] runs a test on: a recursion
/// once per level of a deep input (100,000 types) overflows it at once.
pub(crate) const SMALL_STACK: usize = 256 * 1024;

/// Runs `f` on a thread with a [`SMALL_STACK`], in a child process of the
/// test binary: a stack overflow aborts the process that has it, and so a
/// regression to recursion over a deep input fails the calling test (whose
/// path is `test`, as `concat!(module_path!(), "::name")` gives it) rather
/// than aborting the whole test binary.
pub(crate) fn on_small_stack(test: &str, f: impl FnOnce() + Send + 'static) {
    const CHILD: &str = "HOLLOW_TEST_ON_SMALL_STACK";
    // The path within the crate, which the test harness filters by.
    let name = test.split_once("::").map_or(test, |(_, path)| path);
    if std::env::var_os(CHILD).is_some_and(|v| v == name) {
        std::thread::Builder::new()
            .stack_size(SMALL_STACK)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap();
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--test-threads=1", "--nocapture"])
        .env(CHILD, name)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{name} on a {SMALL_STACK}-byte stack, in a child process: {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}
