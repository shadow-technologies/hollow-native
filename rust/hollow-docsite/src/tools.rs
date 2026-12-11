// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/tools.md`: printing records, comparing two
//! states, checksums and memory use.

use std::error::Error;
use std::io::Write;

use hollow_native::index::UniqueKeyIndex;
use hollow_native::model::{Model, View};
use hollow_native::read::{FieldValue, Ordinal, ReadState};
use hollow_native::schema::{FieldType, Schema};

use crate::movie::Movie;

/// Prints a record of any object type, field by field, without knowing the
/// data model.
fn print_record(
    out: &mut impl Write,
    state: &ReadState,
    type_name: &str,
    ordinal: Ordinal,
) -> Result<(), Box<dyn Error>> {
    let objects = state.object_type(type_name).ok_or("no such object type")?;
    let record = objects.record(ordinal).ok_or("no record at this ordinal")?;
    writeln!(out, "{type_name} {ordinal}:")?;
    for (position, field) in objects.schema().fields().iter().enumerate() {
        let value = match record.read_value(position) {
            None => "null".to_owned(),
            Some(FieldValue::String(s)) => format!("{:?}", s.to_string()),
            Some(FieldValue::Ref(target)) => match field.field_type() {
                FieldType::Reference(to) => format!("-> {to} {target}"),
                _ => format!("-> {target}"),
            },
            Some(other) => format!("{other:?}"),
        };
        writeln!(out, "  {}: {value}", field.name())?;
    }
    Ok(())
}

/// The ids of the movies removed, added and changed between two states.
fn diff_movies(
    out: &mut impl Write,
    older: &ReadState,
    newer: &ReadState,
) -> Result<(), Box<dyn Error>> {
    let model = Model::<Movie>::new()?;
    let (old, new): (View<Movie>, View<Movie>) = (model.bind(older), model.bind(newer));
    let new_by_id = UniqueKeyIndex::primary_key(newer, "Movie")?;
    let old_by_id = UniqueKeyIndex::primary_key(older, "Movie")?;
    for movie in old.all() {
        let id = movie.id().ok_or("a movie without an id")?;
        match new_by_id.find(id).and_then(|ordinal| new.get(ordinal)) {
            None => writeln!(out, "removed: {id}")?,
            Some(now) if now.read_owned()? != movie.read_owned()? => {
                writeln!(out, "changed: {id}")?
            }
            Some(_) => {}
        }
    }
    for movie in new.all() {
        let id = movie.id().ok_or("a movie without an id")?;
        if old_by_id.find(id).is_none() {
            writeln!(out, "added: {id}")?;
        }
    }
    Ok(())
}

fn print_checksums(
    out: &mut impl Write,
    older: &ReadState,
    newer: &ReadState,
) -> std::io::Result<()> {
    writeln!(out, "checksum: {:08x}", newer.checksum() as u32)?;
    // Over the schemas both states share: comparable across a data model change.
    let common = newer.checksum_with_common_schemas(older) as u32;
    writeln!(out, "checksum over the common schemas: {common:08x}")
}

fn print_index_sizes(out: &mut impl Write, state: &ReadState) -> Result<(), Box<dyn Error>> {
    let by_id = UniqueKeyIndex::primary_key(state, "Movie")?;
    writeln!(
        out,
        "primary key index of Movie: {} bytes",
        by_id.approx_heap_size()
    )?;
    Ok(())
}

/// The schemas of a state, as text: what a state holds, at a glance.
fn print_schemas(out: &mut impl Write, state: &ReadState) -> std::io::Result<()> {
    for type_state in state.types() {
        let schema: &Schema = type_state.schema();
        let records = type_state.populated_ordinals().len();
        writeln!(out, "{} ({records} records)", schema.name())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use hollow_native::producer::{InMemoryPublisher, Producer};
    use hollow_native::write;

    use super::*;
    use crate::movie::Actor;
    use crate::testing::check_output;

    fn movie(id: i64, title: &str, year: i32, actors: &[(i64, &str)]) -> Movie {
        Movie {
            id,
            title: title.into(),
            release_year: year,
            actors: actors
                .iter()
                .map(|&(actor_id, name)| Actor {
                    actor_id,
                    actor_name: name.into(),
                })
                .collect::<HashSet<_>>(),
        }
    }

    #[test]
    fn tools() {
        let mut producer = Producer::builder(InMemoryPublisher::new())
            .version_minter(|| 1)
            .build()
            .unwrap();
        let publish = |producer: &mut Producer, movies: &[Movie]| {
            producer
                .run_cycle(|cycle| {
                    let mut writer = cycle.writer();
                    for m in movies {
                        writer.add(m)?;
                    }
                    Ok::<(), write::Error>(())
                })
                .unwrap();
            producer.read_state().unwrap().clone()
        };
        let older = publish(
            &mut producer,
            &[
                movie(1, "The Matrix", 1999, &[(101, "Keanu Reeves")]),
                movie(2, "Beasts of No Nation", 2015, &[]),
                movie(3, "Pulp Fiction", 1994, &[]),
            ],
        );
        let mut producer = Producer::builder(InMemoryPublisher::new())
            .version_minter(|| 2)
            .build()
            .unwrap();
        producer.initialize_data_model_for::<Movie>().unwrap();
        producer.restore_from_state(1, &older).unwrap();
        let newer = publish(
            &mut producer,
            &[
                movie(1, "The Matrix", 1999, &[(101, "Keanu Reeves")]),
                movie(2, "Beasts of No Nation", 2016, &[]),
                movie(4, "Goodfellas", 1990, &[]),
            ],
        );

        let mut out = Vec::new();
        print_record(&mut out, &newer, "Movie", 0).unwrap();
        writeln!(out, "---").unwrap();
        diff_movies(&mut out, &older, &newer).unwrap();
        writeln!(out, "---").unwrap();
        print_schemas(&mut out, &newer).unwrap();
        writeln!(out, "---").unwrap();
        print_checksums(&mut out, &older, &newer).unwrap();
        print_index_sizes(&mut out, &newer).unwrap();
        check_output("tools", &String::from_utf8(out).unwrap());
    }
}
