// SPDX-License-Identifier: Apache-2.0

//! The text of the generator's goldens: for each data model of
//! `tests/generated/`, `codegen::generate` still writes exactly the
//! checked-in source, whatever the order of the schemas. `tests/codegen.rs`
//! compiles that source and checks that it maps back to the schemas.
//!
//! After a deliberate change of the generator, write the goldens again with
//! `HOLLOW_NATIVE_BLESS=1 cargo test -p hollow-native --test codegen_goldens`
//! and review the diff.

#[path = "generated/inputs.rs"]
mod inputs;

use hollow_native::codegen;
use inputs::{GOLDENS, config, dir, schemas};

#[test]
fn the_generator_writes_the_goldens() {
    let bless = std::env::var_os("HOLLOW_NATIVE_BLESS").is_some();
    for name in GOLDENS {
        let source = codegen::generate(&schemas(name), &config()).unwrap();
        let path = dir().join(format!("{name}.rs"));
        if bless {
            std::fs::write(&path, &source).unwrap();
            continue;
        }
        let golden = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            golden == source,
            "{} is not what the generator writes; run with HOLLOW_NATIVE_BLESS=1 and review the diff",
            path.display()
        );
        // Deterministic: the same text again, whatever the input order.
        let mut reversed = schemas(name);
        reversed.reverse();
        assert_eq!(codegen::generate(&reversed, &config()).unwrap(), source);
    }
}
