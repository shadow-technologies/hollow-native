// SPDX-License-Identifier: Apache-2.0

//! A measurement, ignored by default: the memory writing a snapshot takes
//! beyond the write state's, on Linux. It fills a write state with about
//! 90 MB of records in 4 MiB type shards, resets the process's peak
//! resident set (`/proc/self/clear_refs`), writes the snapshot to a sink,
//! and prints how far the peak rose above the resident set before the
//! write. The write uses as many threads as the process may run on: run
//! with `taskset -c 0` for one, `taskset -c 0-3` for four, as
//! `cargo test --release -p hollow-native --test write_memory -- --ignored --nocapture`.

use std::io::{self, Write};

use hollow_native::schema;
use hollow_native::write::WriteState;

/// A field of `/proc/self/status`, in bytes.
fn status(field: &str) -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix(field))?;
    let kb: u64 = line.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kb * 1024)
}

/// Counts the bytes written.
struct Counter(u64);

impl Write for Counter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
#[ignore = "a measurement"]
fn measure_snapshot_write_memory() {
    const RECORDS: i64 = 1_500_000;
    let mut state = WriteState::new();
    for s in schema::parse_all("Doc { long id; string body; }").unwrap() {
        state.add_type(s).unwrap();
    }
    state.set_target_max_type_shard_size(4 << 20);
    {
        let doc = state.object_type("Doc").unwrap();
        let mut writer = state.writer();
        let filler = "x".repeat(48);
        for i in 0..RECORDS {
            let body = format!("{i:010} {filler}");
            writer
                .object(&doc)
                .set_long(0, i)
                .set_str(1, &body)
                .add()
                .unwrap();
        }
    }
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    for _ in 0..2 {
        let mut out = Counter(0);
        std::fs::write("/proc/self/clear_refs", "5").expect("Linux: reset the peak");
        let before = status("VmRSS:").unwrap();
        state.write_snapshot(&mut out).unwrap();
        let peak = status("VmHWM:").unwrap();
        println!(
            "{threads} thread(s): snapshot {:.1} MiB, peak above the state {:.1} MiB",
            out.0 as f64 / f64::from(1 << 20),
            peak.saturating_sub(before) as f64 / f64::from(1 << 20)
        );
    }
}
