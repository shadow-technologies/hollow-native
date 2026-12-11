// SPDX-License-Identifier: Apache-2.0

//! The data of the parity suite's object-mapper model (`produce-mapped`):
//! every movie of every cycle, a fixed formula of its index and revision,
//! exactly as `parity/java/src/com/shadow/hollow/parity/Mapped.java` and
//! `go/parity/godriver/mapped.go` define it. Shared by the example
//! `derive_mapped` and the parity driver; the model itself is
//! `models/mapped.rs`.

#![allow(dead_code, reason = "each user takes part of the data")]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::mapped::{Country, Genre, Movie, Person, ReleaseInfo, Studio};

/// The number of cycles, publishing versions 1 to 4.
pub(crate) const CYCLES: i32 = 4;

/// Whether movie `id` is part of the state of cycle `c` (1-based).
pub(crate) fn present(id: i32, c: i32) -> bool {
    id >= c && id <= 9 + 2 * c && id % 7 != c
}

/// How many times movie `id` has changed by cycle `c`.
pub(crate) fn revision(id: i32, c: i32) -> i32 {
    (2..=c).filter(|k| (id * 7 + k) % 5 == 0).count() as i32
}

/// Person `id`.
pub(crate) fn person(id: i64) -> Person {
    Person {
        id,
        name: format!("Person {id}"),
    }
}

/// The release of a movie in country `code` in `year`.
pub(crate) fn release(code: &str, year: i32) -> ReleaseInfo {
    ReleaseInfo {
        country: Country { code: code.into() },
        year,
    }
}

/// Movie `i` of cycle `c`: every field a formula of `i` and its revision,
/// as in `Mapped.java`.
pub(crate) fn movie(i: i32, c: i32, studios: &[Arc<Studio>]) -> Movie {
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

/// The studios movies share: `Arc`s, so that each is one value however
/// many movies hold it, as in Java.
pub(crate) fn studios() -> Vec<Arc<Studio>> {
    (0..3)
        .map(|k| {
            Arc::new(Studio {
                name: format!("Studio {k}"),
                country: ["US", "UK", "FR"][k].into(),
            })
        })
        .collect()
}

/// The movies of cycle `c` (1-based).
pub(crate) fn cycle(c: i32, studios: &[Arc<Studio>]) -> Vec<Movie> {
    (1..=9 + 2 * CYCLES)
        .filter(|&i| present(i, c))
        .map(|i| movie(i, c, studios))
        .collect()
}
