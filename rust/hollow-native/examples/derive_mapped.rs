// SPDX-License-Identifier: Apache-2.0

//! The parity driver's `produce-mapped` command on this API, as an
//! application would write it: the suite's object-mapper model (one of each
//! mapping feature, `models/mapped.rs`, with its derive expansion written
//! out), published through the object mapper over four cycles, then read
//! back through the typed API.
//!
//! ```text
//! cargo run --example derive_mapped -- OUT
//! ```

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime};

use hollow_native::consumer::{Consumer, FilesystemRetriever};
use hollow_native::model::Model;
use hollow_native::producer::{Cycle, FilesystemPublisher, Producer};
use hollow_native::write;

#[path = "models/mapped.rs"]
mod mapped;

use mapped::{Country, Genre, Movie, Person, ReleaseInfo, Studio};

const CYCLES: i32 = 4;

/// Whether movie `id` is part of the state of cycle `c` (1-based).
fn present(id: i32, c: i32) -> bool {
    id >= c && id <= 9 + 2 * c && id % 7 != c
}

/// How many times movie `id` has changed by cycle `c`.
fn revision(id: i32, c: i32) -> i32 {
    (2..=c).filter(|k| (id * 7 + k) % 5 == 0).count() as i32
}

fn person(id: i64) -> Person {
    Person {
        id,
        name: format!("Person {id}"),
    }
}

fn release(code: &str, year: i32) -> ReleaseInfo {
    ReleaseInfo {
        country: Country { code: code.into() },
        year,
    }
}

/// Movie `i` of cycle `c`: every field a formula of `i` and its revision,
/// as in `Mapped.java`.
fn movie(i: i32, c: i32, studios: &[Arc<Studio>]) -> Movie {
    let r = revision(i, c);
    let mut cast = vec![person(i64::from(i % 5)), person(i64::from(i % 5 + 1))];
    if r > 0 {
        cast.push(person(i64::from(10 + r)));
    }
    let mut tags = HashSet::new();
    if i % 9 != 0 {
        tags.insert(format!("tag{}", i % 3));
        tags.insert(format!("tag{}", i % 4 + 10));
    }
    let crew = HashSet::from([person(i64::from(i % 4)), person(i64::from(i % 4 + 2))]);
    let mut awards = HashMap::new();
    if i % 2 == 0 {
        awards.insert(format!("Best {}", i % 3), 2000 + i);
    }
    Movie {
        id: i64::from(i),
        year: 1990 + i + r,
        runtime: (90 + i) as i16,
        age_rating: (i % 18 - 5) as i8,
        grade: (u16::from(b'A') + (i % 5) as u16),
        released: i % 2 == 0,
        rating: (i % 10) as f32 * 0.5,
        score: f64::from(i) * 1.25 + f64::from(r),
        title: if r > 0 {
            format!("Title {i} r{r}")
        } else {
            format!("Title {i}")
        },
        code: format!("C{i}"),
        original_title: format!("Original {}", i % 3),
        tagline: (i % 3 != 0).then(|| format!("Tagline {}", i % 4)),
        budget: (i % 4 != 0).then_some(i * 1000 + r),
        box_office: (i % 5 != 0).then_some(i64::from(i) * 1_000_000),
        sequel_number: Some((i % 3) as i16),
        region: Some((i % 4 - 2) as i8),
        initial: Some(u16::from(b'a') + (i % 26) as u16),
        color: Some(i % 3 != 1),
        aspect: Some(1.5 + (i % 3) as f32 * 0.25),
        gross: (i % 6 != 0).then_some(f64::from(i) * 2.5),
        views: Some(i64::from(i) * 100 + i64::from(r)),
        poster: (i % 5 != 1).then(|| vec![i as u8, (i * 3) as u8, r as u8]),
        genre: [
            Genre::Drama,
            Genre::Comedy,
            Genre::Action,
            Genre::Documentary,
        ][(i % 4) as usize],
        premiere: (i % 7 != 0).then(|| {
            let millis = 1_600_000_000_000
                + u64::from(i.unsigned_abs()) * 86_400_000
                + u64::from(r.unsigned_abs()) * 1000;
            SystemTime::UNIX_EPOCH + Duration::from_millis(millis)
        }),
        studio: (i % 6 != 5).then(|| Arc::clone(&studios[(i % 3) as usize])),
        cast: (i % 8 != 7).then_some(cast),
        tags,
        crew: crew.clone(),
        crew_by_name: crew,
        ratings: HashMap::from([("imdb".into(), i % 10), ("rt".into(), (i * 7) % 100 + r)]),
        awards,
        keywords: vec![format!("kw{}", i % 5), format!("kw{}", i % 2)],
        releases: HashSet::from([release("US", 2000 + i % 3), release("UK", 2001)]),
        cache: "not published".into(),
        note: "not published".into(),
    }
}

/// `produce-mapped --out DIR`: publishes versions 1 to 4, a snapshot every
/// cycle, through the object mapper.
fn produce_mapped(out: &str) -> Result<(), Box<dyn Error>> {
    let next = AtomicI64::new(0);
    let mut producer = Producer::builder(FilesystemPublisher::new(out))
        .num_states_between_snapshots(0)
        .version_minter(move || next.fetch_add(1, Ordering::Relaxed) + 1)
        .build()?;
    // Java's `initializeDataModel(Movie.class)`: every type Movie reaches,
    // with the shard counts its options pin.
    producer.initialize_data_model_for::<Movie>()?;
    let studios: Vec<Arc<Studio>> = (0..3)
        .map(|k| {
            Arc::new(Studio {
                name: format!("Studio {k}"),
                country: ["US", "UK", "FR"][k].into(),
            })
        })
        .collect();
    for c in 1..=CYCLES {
        producer.run_cycle(|cycle: &Cycle<'_>| {
            let mut writer = cycle.writer();
            for i in (1..=9 + 2 * CYCLES).filter(|&i| present(i, c)) {
                writer.add(&movie(i, c, &studios))?;
            }
            Ok::<(), write::Error>(())
        })?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = std::env::args().nth(1).ok_or("usage: derive_mapped OUT")?;
    produce_mapped(&out)?;

    // Read the last version back through the typed API.
    let movies = Model::<Movie>::new()?;
    for schema in movies.schemas() {
        println!("{schema}");
    }
    let consumer = Consumer::builder(FilesystemRetriever::new(&out)).build();
    let bundle = consumer.refresh_to(i64::from(CYCLES))?;
    let view = movies.bind(bundle.state());
    for movie in view.all() {
        let studio = movie.studio().and_then(|s| s.name()).map(|n| n.to_string());
        let genre = movie.genre().and_then(|g| g.get());
        let awards: Vec<_> = movie
            .awards()
            .into_iter()
            .flat_map(|m| m.iter())
            .map(|(name, year)| (name.to_string(), year))
            .collect();
        let release_years: Vec<_> = movie
            .releases()
            .into_iter()
            .flat_map(|s| s.iter())
            .filter_map(|r| Some((r.country()?.code()?.to_string(), r.year()?)))
            .collect();
        println!(
            "{:?} {:?} {studio:?} {genre:?} {awards:?} {release_years:?} premiere {:?}",
            movie.id(),
            movie.title(),
            movie.premiere(),
        );
        // The owned value comes back equal, but for its `skip` fields.
        let owned = movie.read_owned()?;
        assert!(owned.cache.is_empty());
    }
    Ok(())
}
