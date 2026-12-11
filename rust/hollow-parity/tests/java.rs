// SPDX-License-Identifier: Apache-2.0

//! Rust's producer against Java Hollow beyond the parity suite, as Go's
//! `parity/compaction_test.go` and `concurrent_test.go` check Go's:
//!
//! - a delta chain with compaction cycles, unbounded and with a byte
//!   budget, which Java consumes: at every version, the state Java reaches
//!   through the deltas, and back through the reverse deltas, is that
//!   version's snapshot, ordinals included, and Java and Rust dump the same
//!   data;
//! - the same chain populated from one thread and from four, from which
//!   Java reads the same data.
//!
//! They need a JDK and the Hollow submodule (the Java driver is built with
//! `parity/java/build.sh`); without them they are skipped with a message,
//! unless `HOLLOW_PARITY_REQUIRE_JAVA=1` is set, as in the Go suite.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicI64, Ordering};

use hollow_native::producer::{FilesystemBlobStager, FilesystemPublisher, Producer};
use hollow_native::schema;
use hollow_native::write::{CompactionConfig, WriteState, Writer};

const MODEL: &str = "Movie @PrimaryKey(id) { long id; String title; SetOfString tags; ListOfPerson cast; MapOfStringToLong votes; }
Person @PrimaryKey(id) { long id; String name; }
String { string value; }
Long { long value; }
SetOfString Set<String>;
ListOfPerson List<Person>;
MapOfStringToLong Map<String, Long>;";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The Java driver's jar, or `None` (with the reason printed) when Java is
/// not available and not required.
fn java_driver() -> Option<PathBuf> {
    let required = std::env::var_os("HOLLOW_PARITY_REQUIRE_JAVA").is_some_and(|v| v == "1");
    let root = repo_root();
    let missing = |why: String| {
        assert!(!required, "the Java driver is required: {why}");
        eprintln!("skipping: Java reference driver unavailable: {why}");
        None
    };
    for tool in ["java", "javac", "jar"] {
        if Command::new(tool).arg("-version").output().is_err() {
            return missing(format!("{tool} not on PATH"));
        }
    }
    if !root.join("third_party/hollow-java/hollow/src").exists() {
        return missing("Hollow submodule not initialized".into());
    }
    let out = Command::new(root.join("parity/java/build.sh"))
        .output()
        .expect("run parity/java/build.sh");
    assert!(
        out.status.success(),
        "build the Java driver: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(PathBuf::from(String::from_utf8(out.stdout).unwrap().trim()))
}

/// A scratch directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("hollow-java-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One step's dumps, without header tags.
#[derive(Debug, PartialEq)]
struct Dump {
    ordinal: String,
    checksum: String,
    logical: String,
}

/// Runs a driver's `dump` over `steps` of the store `blobs`.
fn dump(driver: &Driver<'_>, blobs: &Path, out: &Path, steps: &[String]) -> Vec<Dump> {
    let mut cmd = match driver {
        Driver::Java(jar) => {
            let mut c = Command::new("java");
            c.arg("-Xmx1g").arg("-jar").arg(jar);
            c
        }
        Driver::Rust => Command::new(env!("CARGO_BIN_EXE_hollow-parity")),
    };
    cmd.arg("dump")
        .arg("--blobs")
        .arg(blobs)
        .arg("--out")
        .arg(out);
    cmd.args(["--mode", "both"]).args(steps);
    let status = cmd.output().expect("run the driver");
    assert!(
        status.status.success(),
        "dump: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    (0..steps.len())
        .map(|i| {
            let read = |kind: &str| {
                let text = fs::read_to_string(out.join(format!("step-{i}.{kind}.dump")))
                    .unwrap_or_else(|e| {
                        let why = fs::read_to_string(out.join(format!("step-{i}.error")))
                            .unwrap_or_default();
                        panic!("step {i} ({}): {e} {why}", steps[i])
                    });
                text.lines()
                    .filter(|l| !l.starts_with("tag "))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            Dump {
                ordinal: read("ordinal"),
                checksum: read("checksum"),
                logical: read("logical"),
            }
        })
        .collect()
}

enum Driver<'a> {
    Java(&'a Path),
    Rust,
}

/// The forward and backward steps over a chain of versions.
fn steps(versions: &[i64]) -> (Vec<String>, Vec<String>) {
    let n = versions.len();
    let mut forward = vec![format!("snapshot:{}", versions[0])];
    let mut backward = vec![format!("snapshot:{}", versions[n - 1])];
    for i in 1..n {
        forward.push(format!("delta:{}-{}", versions[i - 1], versions[i]));
        let j = n - 1 - i;
        backward.push(format!("reversedelta:{}-{}", versions[j + 1], versions[j]));
    }
    (forward, backward)
}

/// Adds the movie `id` of cycle `cycle`.
fn add_movie(
    state: &WriteState,
    w: &mut Writer<'_>,
    id: i64,
    cycle: i64,
) -> Result<u32, hollow_native::write::Error> {
    let string = state.object_type("String")?;
    let long = state.object_type("Long")?;
    let person = state.object_type("Person")?;
    let movie = state.object_type("Movie")?;
    let (tags_t, cast_t, votes_t) = (
        state.set_type("SetOfString")?,
        state.list_type("ListOfPerson")?,
        state.map_type("MapOfStringToLong")?,
    );
    let s = |w: &mut Writer<'_>, text: &str| w.object(&string).set_str(0, text).add();
    let title = s(w, &format!("movie {id} v{}", cycle % 2))?;
    let tags = [
        s(w, &format!("tag-{}", id % 7))?,
        s(w, &format!("only-{id}"))?,
    ];
    let tags = w.add_set(&tags_t, &tags)?;
    let mut cast = Vec::new();
    for (pid, name) in [
        (id % 50, format!("person {}", id % 50)),
        (1000 + id, "extra".to_owned()),
    ] {
        let n = s(w, &name)?;
        cast.push(w.object(&person).set_long(0, pid).set_ref(1, n).add()?);
    }
    let cast = w.add_list(&cast_t, &cast)?;
    let mut votes = Vec::new();
    for (k, v) in [("up", id), ("down", id % 3)] {
        let k = s(w, k)?;
        let v = w.object(&long).set_long(0, v).add()?;
        votes.push((k, v));
    }
    let votes = w.add_map(&votes_t, &votes)?;
    w.object(&movie)
        .set_long(0, id)
        .set_ref(1, title)
        .set_ref(2, tags)
        .set_ref(3, cast)
        .set_ref(4, votes)
        .add()
}

fn producer(dir: &Path, staging: &Path) -> Producer {
    let next = AtomicI64::new(0);
    let mut p = Producer::builder(FilesystemPublisher::new(dir))
        .blob_stager(FilesystemBlobStager::new(staging))
        .version_minter(move || next.fetch_add(1, Ordering::Relaxed) + 1)
        .build()
        .unwrap();
    p.initialize_data_model(&schema::parse_all(MODEL).unwrap())
        .unwrap();
    p
}

/// Checks a chain with Java: forward and backward each version lands on
/// its snapshot, ordinals included. Returns Java's forward dumps.
fn check_chain(
    jar: &Path,
    blobs: &Path,
    scratch: &Path,
    name: &str,
    versions: &[i64],
) -> Vec<Dump> {
    let (forward, backward) = steps(versions);
    let java = Driver::Java(jar);
    let fwd = dump(
        &java,
        blobs,
        &scratch.join(format!("{name}-forward")),
        &forward,
    );
    let back = dump(
        &java,
        blobs,
        &scratch.join(format!("{name}-backward")),
        &backward,
    );
    let snapshots: Vec<String> = versions.iter().map(|v| format!("snapshot:{v}")).collect();
    let snaps: Vec<Dump> = snapshots
        .iter()
        .enumerate()
        .map(|(i, s)| {
            dump(
                &java,
                blobs,
                &scratch.join(format!("{name}-snapshot-{i}")),
                std::slice::from_ref(s),
            )
            .remove(0)
        })
        .collect();
    for (i, v) in versions.iter().enumerate() {
        let b = &back[versions.len() - 1 - i];
        for (what, got) in [("forward deltas", &fwd[i]), ("reverse deltas", b)] {
            assert!(
                got.ordinal == snaps[i].ordinal && got.checksum == snaps[i].checksum,
                "version {v}: Java's state through the {what} differs from the snapshot"
            );
        }
    }
    fwd
}

#[test]
fn java_consumes_a_chain_with_compaction_cycles() {
    let Some(jar) = java_driver() else { return };
    let scratch = Scratch::new("compaction");
    let (blobs, staging) = (scratch.0.join("blobs"), scratch.0.join("staging"));
    let mut p = producer(&blobs, &staging);
    let mut versions = Vec::new();
    let cycle = |p: &mut Producer, n: i64, keep: &dyn Fn(i64) -> bool| {
        let v = p
            .run_cycle(|c| {
                let mut w = c.writer();
                (0..400)
                    .filter(|&id| keep(id))
                    .try_for_each(|id| add_movie(c.state(), &mut w, id, n).map(|_| ()))
            })
            .unwrap();
        v.unwrap()
    };
    let compact = |p: &mut Producer, config: &CompactionConfig, versions: &mut Vec<i64>| {
        let mut n = 0;
        while let Some(v) = p.run_compaction_cycle(config).unwrap() {
            versions.push(v);
            n += 1;
            assert!(n < 100, "compaction does not converge");
        }
        n
    };
    versions.push(cycle(&mut p, 0, &|_| true));
    versions.push(cycle(&mut p, 0, &|id| id % 3 == 0));
    let unbounded = compact(&mut p, &CompactionConfig::default(), &mut versions);
    assert!(unbounded > 0, "nothing was compacted");
    versions.push(cycle(&mut p, 0, &|id| id % 6 == 0));
    let mut budget = CompactionConfig::default();
    budget.approx_delta_bytes_per_cycle = Some(2000);
    let gradual = compact(&mut p, &budget, &mut versions);
    assert!(gradual >= 2, "gradual compaction took {gradual} cycles");
    versions.push(cycle(&mut p, 1, &|id| id % 6 == 0 || id > 390));
    eprintln!(
        "compaction: {unbounded} unbounded and {gradual} gradual cycles in a chain of {versions:?}"
    );

    let java = check_chain(&jar, &blobs, &scratch.0, "java", &versions);
    let (forward, _) = steps(&versions);
    let rust = dump(
        &Driver::Rust,
        &blobs,
        &scratch.0.join("rust-forward"),
        &forward,
    );
    for (i, v) in versions.iter().enumerate() {
        assert_eq!(
            rust[i].logical, java[i].logical,
            "version {v}: Rust and Java see different data"
        );
    }
}

#[test]
fn java_reads_the_same_data_from_a_chain_populated_from_four_threads() {
    let Some(jar) = java_driver() else { return };
    let scratch = Scratch::new("concurrent");
    let cycles: [(i64, i64); 4] = [(0, 1500), (400, 1800), (0, 200), (100, 2400)];
    let produce = |name: &str, threads: i64| -> (PathBuf, Vec<i64>) {
        let blobs = scratch.0.join(name);
        let mut p = producer(&blobs, &scratch.0.join(format!("{name}-staging")));
        let mut versions = Vec::new();
        for (n, &(from, to)) in cycles.iter().enumerate() {
            let v = p.run_cycle(|c| {
                std::thread::scope(|s| {
                    let workers: Vec<_> = (0..threads)
                        .map(|t| {
                            s.spawn(move || {
                                let mut w = c.writer();
                                // Each thread adds its share and its
                                // neighbour's: every record is added twice,
                                // concurrently.
                                for id in from..to {
                                    let share = id % threads;
                                    if share == t || share == (t + 1) % threads {
                                        add_movie(c.state(), &mut w, id, n as i64)?;
                                    }
                                }
                                Ok::<(), hollow_native::write::Error>(())
                            })
                        })
                        .collect();
                    workers
                        .into_iter()
                        .try_for_each(|w| w.join().expect("worker panicked"))
                })
            });
            versions.push(v.unwrap().unwrap());
        }
        (blobs, versions)
    };
    let (seq, seq_versions) = produce("sequential", 1);
    let (conc, versions) = produce("concurrent", 4);
    assert_eq!(seq_versions, versions);
    let conc_dumps = check_chain(&jar, &conc, &scratch.0, "java-concurrent", &versions);
    let (forward, _) = steps(&versions);
    let seq_dumps = dump(
        &Driver::Java(&jar),
        &seq,
        &scratch.0.join("java-sequential"),
        &forward,
    );
    let mut reordered = 0;
    for (i, v) in versions.iter().enumerate() {
        if conc_dumps[i].ordinal != seq_dumps[i].ordinal {
            reordered += 1;
        }
        assert_eq!(
            conc_dumps[i].logical, seq_dumps[i].logical,
            "version {v}: the concurrently populated chain holds other data than the sequential one"
        );
    }
    // Otherwise the two chains are the same blobs, and the comparison
    // proves nothing about concurrent population.
    assert!(
        reordered > 0,
        "four threads assigned every ordinal as one did"
    );
    eprintln!(
        "Java followed a chain populated from four threads, forward and backward; data equal to the sequential chain (ordinals differ in {reordered} of {} versions)",
        versions.len()
    );
}
