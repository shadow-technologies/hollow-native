// SPDX-License-Identifier: Apache-2.0

//! Looking elements up inside sets and maps by their hash key: Java's
//! `findElement` and `findEntry`, typed and dynamically typed.
//!
//! ```text
//! cargo run --example hash_keys -- /data/movies/snapshot-1
//! ```
//!
//! The data model:
//!
//! ```text
//! Actor @PrimaryKey(actorId) { long actorId; string actorName; }
//! SetOfActor Set<Actor> @HashKey(actorId);
//! Award { int year; string category; }
//! AwardsOfMovie Map<Award, Actor> @HashKey(year, category);
//! Movie @PrimaryKey(id) { long id; SetOfActor actors; AwardsOfMovie awards; }
//! ```

use std::error::Error;
use std::fs::File;
use std::io::BufReader;

use hollow_native::read::{KeyValue, ReadState};
use hollow_native::schema::FieldType;

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args().nth(1).ok_or("usage: hash_keys SNAPSHOT")?;
    let state = ReadState::read_snapshot(BufReader::new(File::open(path)?))?;

    let movies = state.object_type("Movie").ok_or("no Movie")?;
    let casts = state.set_type("SetOfActor").ok_or("no SetOfActor")?;
    let awards = state.map_type("AwardsOfMovie").ok_or("no AwardsOfMovie")?;
    let actors_field = movies.field_index("actors").ok_or("no Movie.actors")?;
    let awards_field = movies.field_index("awards").ok_or("no Movie.awards")?;

    for movie in movies.populated_ordinals() {
        // A set, by a one-field hash key: the actor with id 102.
        if let Some(cast) = movies
            .read_ref(movie, actors_field)
            .and_then(|set| casts.record(set))
        {
            if let Some(actor) = cast.find(102_i64) {
                println!("movie {movie}: actor 102 is record {actor}");
                // Membership by ordinal (Java's contains).
                assert!(cast.contains(actor));
            }
        }

        // A map, by a compound hash key of its key type: a tuple, in key
        // field order.
        if let Some(movie_awards) = movies
            .read_ref(movie, awards_field)
            .and_then(|map| awards.record(map))
        {
            if let Some((award, winner)) = movie_awards.find((1999, "Best Actor")) {
                println!("movie {movie}: award {award} went to actor {winner}");
                // The value for a key record (Java's get).
                assert_eq!(movie_awards.get(award), Some(winner));
            }
        }
    }

    // Keys known only at run time: values parsed from text, converted with
    // the key field types the state reports. This is the parity driver's
    // `setFind` and `mapFind` queries.
    let text = ["1999", "Best Actor"];
    let types = awards
        .hash_key_types()
        .ok_or("AwardsOfMovie has no usable hash key")?;
    let key = parse_key(&text, types)?;
    for map in awards.records() {
        if let Some((award, winner)) = map.find(&key[..]) {
            println!("{}:{award}={winner}", map.ordinal());
        }
    }
    Ok(())
}

/// Converts key values given as text to the key field types.
fn parse_key<'a>(
    text: &[&'a str],
    types: &[FieldType],
) -> Result<Vec<KeyValue<'a>>, Box<dyn Error>> {
    if text.len() != types.len() {
        return Err(format!("{} values for a key of {} fields", text.len(), types.len()).into());
    }
    text.iter()
        .zip(types)
        .map(|(value, field_type)| {
            Ok(match field_type {
                FieldType::Int => KeyValue::Int(value.parse()?),
                FieldType::Long => KeyValue::Long(value.parse()?),
                FieldType::Boolean => KeyValue::Bool(value.parse()?),
                FieldType::Float => KeyValue::Float(value.parse()?),
                FieldType::Double => KeyValue::Double(value.parse()?),
                FieldType::String => KeyValue::String(value),
                FieldType::Bytes => KeyValue::Bytes(value.as_bytes()),
                FieldType::Reference(_) => KeyValue::Ref(value.parse()?),
            })
        })
        .collect()
}
