// SPDX-License-Identifier: Apache-2.0

//! What the tests of the samples share: temporary directories, and the
//! comparison of what a sample prints with its recorded output.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{env, fs, process};

/// A directory under the system's temporary directory, removed on drop.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    /// Creates an empty directory whose name starts with `name`.
    pub(crate) fn new(name: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!("hollow-docsite-{name}-{}-{n}", process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create a temporary directory");
        TempDir(path)
    }

    /// The directory.
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Compares what a sample printed with `output/<name>.txt`, which the
/// pages quote; with `DOCSITE_UPDATE` set in the environment, rewrites the
/// file instead.
pub(crate) fn check_output(name: &str, got: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("output")
        .join(format!("{name}.txt"));
    if env::var_os("DOCSITE_UPDATE").is_some() {
        fs::write(&path, got).expect("write the recorded output");
        return;
    }
    let want = fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "{}: {err} (DOCSITE_UPDATE=1 cargo test -p hollow-docsite creates it)",
            path.display()
        )
    });
    assert!(
        got == want,
        "the output of {name} changed (DOCSITE_UPDATE=1 cargo test -p hollow-docsite records it); got:\n{got}\nwant:\n{want}"
    );
}
