// SPDX-License-Identifier: Apache-2.0

//! `produce --incremental true`: the cycles of a scenario through the
//! incremental producer.

use std::error::Error;
use std::path::Path;

use hollow_native::producer::ProducerBuilder;
use hollow_native::schema::Schema;

use crate::scenario::Scenario;

pub(crate) fn run(
    _builder: ProducerBuilder,
    _scenario: &Scenario,
    _schemas: &[Schema],
    _out: &Path,
    _restore: Option<i64>,
    _from: usize,
    _to: usize,
) -> Result<(), Box<dyn Error>> {
    Err("produce --incremental is not implemented yet".into())
}
