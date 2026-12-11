// SPDX-License-Identifier: Apache-2.0

//! The typed workloads of `bench`, outside the driver protocol: they measure
//! the typed layer (`hollow_native::model`) against the by-position API on
//! the performance comparison's catalog model (`models/catalog.rs`, the
//! hand-written expansion of `scenario.CatalogModel()`).
//!
//! - `read-all-typed` reads every field of every record through typed
//!   handles and folds the same digest as `read-all`, which proves it read
//!   everything, at the cost the two can then be compared on;
//! - `populate-typed` adds the snapshot's titles, read back as owned values,
//!   to a fresh write state through the object mapper (`Writer::add`), and
//!   `populate-by-position` adds the same values through `RecordBuilder`s,
//!   written by hand as an application without the mapper would.

use std::error::Error;
use std::time::Instant;

use hollow_native::model::{Model, View};
use hollow_native::read::{Ordinal, ReadState};
use hollow_native::write::{self, ListType, MapType, ObjectType, SetType, WriteState, Writer};

use super::{BenchResult, Phase, heap_bytes};
use crate::args::Args;

#[path = "../../hollow-native/examples/models/catalog.rs"]
pub(crate) mod catalog;

use catalog::{Credit, HString, Person, Studio, Title};

/// The value a null folds as, and the fold, as `read-all` defines them.
const NULL: u64 = 7;

#[inline]
fn fold(d: u64, v: u64) -> u64 {
    d.wrapping_mul(31).wrapping_add(v)
}

/// Folds an optional value.
#[inline]
fn fold_opt(d: u64, v: Option<u64>) -> u64 {
    fold(d, v.unwrap_or(NULL))
}

/// The catalog model bound to one state: a view per type, as `read-all`
/// visits them (by name).
pub(crate) struct CatalogViews {
    credit: View<Credit>,
    credits: View<Vec<Credit>>,
    attributes: View<std::collections::HashMap<HString, HString>>,
    person: View<Person>,
    genres: View<std::collections::HashSet<HString>>,
    string: View<HString>,
    studio: View<Studio>,
    title: View<Title>,
}

/// The models of the catalog's types, described once.
pub(crate) struct CatalogModels {
    credit: Model<Credit>,
    credits: Model<Vec<Credit>>,
    attributes: Model<std::collections::HashMap<HString, HString>>,
    person: Model<Person>,
    genres: Model<std::collections::HashSet<HString>>,
    string: Model<HString>,
    studio: Model<Studio>,
    title: Model<Title>,
}

impl CatalogModels {
    pub(crate) fn new() -> Result<CatalogModels, hollow_native::model::Error> {
        Ok(CatalogModels {
            credit: Model::new()?,
            credits: Model::new()?,
            attributes: Model::new()?,
            person: Model::new()?,
            genres: Model::new()?,
            string: Model::new()?,
            studio: Model::new()?,
            title: Model::new()?,
        })
    }

    /// Binds every type to `state`.
    pub(crate) fn bind(&self, state: &ReadState) -> CatalogViews {
        CatalogViews {
            credit: self.credit.bind(state),
            credits: self.credits.bind(state),
            attributes: self.attributes.bind(state),
            person: self.person.bind(state),
            genres: self.genres.bind(state),
            string: self.string.bind(state),
            studio: self.studio.bind(state),
            title: self.title.bind(state),
        }
    }
}

/// The ordinal of a handle, folded as a reference.
macro_rules! ordinal {
    ($handle:expr) => {
        $handle.map(|h| u64::from(h.ordinal()))
    };
}

/// The `read-all` digest of a catalog state, read through typed handles:
/// the types in name order, each record's fields in schema order. Returns
/// the digest and the number of values read.
pub(crate) fn read_all_typed(v: &CatalogViews) -> (u64, u64) {
    let mut d = 0u64;
    let mut ops = 0u64;
    let int = |x: Option<i32>| x.map(|x| i64::from(x) as u64);
    let bool_ = |x: Option<bool>| x.map(|x| if x { 1 } else { 2 });
    // Credit
    for c in v.credit.all() {
        d = fold_opt(d, ordinal!(c.person()));
        d = fold_opt(d, ordinal!(c.role()));
        d = fold_opt(d, int(c.billing()));
        ops += 3;
    }
    // ListOfCredit
    for list in v.credits.all() {
        d = fold(d, list.len() as u64);
        for credit in list.iter() {
            d = fold(d, u64::from(credit.ordinal()));
        }
        ops += list.len() as u64 + 1;
    }
    // MapOfStringToString
    for map in v.attributes.all() {
        let (mut size, mut sum) = (0u64, 0u64);
        for (k, value) in map.iter() {
            size += 1;
            sum = sum.wrapping_add(fold(u64::from(k.ordinal()), u64::from(value.ordinal())));
        }
        d = fold(fold(d, size), sum);
        ops += size + 1;
    }
    // Person
    for p in v.person.all() {
        d = fold_opt(d, ordinal!(p.name()));
        d = fold_opt(d, int(p.born()));
        ops += 2;
    }
    // SetOfString
    for set in v.genres.all() {
        let (mut size, mut sum) = (0u64, 0u64);
        for s in set.iter() {
            size += 1;
            sum = sum.wrapping_add(u64::from(s.ordinal()));
        }
        d = fold(fold(d, size), sum);
        ops += size + 1;
    }
    // String
    for s in v.string.all() {
        d = fold_opt(d, s.value().map(|s| 1000 + s.code_point_count() as u64));
        ops += 1;
    }
    // Studio
    for s in v.studio.all() {
        d = fold_opt(d, ordinal!(s.name()));
        d = fold_opt(d, ordinal!(s.country()));
        ops += 2;
    }
    // Title
    for t in v.title.all() {
        d = fold_opt(d, t.id().map(|x| x as u64));
        d = fold_opt(d, ordinal!(t.name()));
        d = fold_opt(d, int(t.year()));
        d = fold_opt(d, t.rating().map(|x| u64::from(x.to_bits())));
        d = fold_opt(d, t.score().map(f64::to_bits));
        d = fold_opt(d, bool_(t.released()));
        d = fold_opt(d, ordinal!(t.studio()));
        d = fold_opt(d, ordinal!(t.credits()));
        d = fold_opt(d, ordinal!(t.genres()));
        d = fold_opt(d, ordinal!(t.attributes()));
        d = fold_opt(d, t.artwork().map(|b| 1000 + b.len() as u64));
        ops += 11;
    }
    (d, ops)
}

/// `read-all-typed`: as `read-all`, through typed handles. The views are
/// bound in each iteration, as a consumer binds them once per version.
pub(super) fn read_all(
    args: &Args,
    iterations: usize,
    r: &mut BenchResult,
) -> Result<(), Box<dyn Error>> {
    let state = super::load(args)?;
    let models = CatalogModels::new()?;
    let mut phase = Phase {
        name: "scan",
        ops: 0,
        ns: Vec::with_capacity(iterations),
    };
    for _ in 0..iterations {
        let start = Instant::now();
        let views = models.bind(std::hint::black_box(&state));
        let (d, ops) = read_all_typed(&views);
        phase.ns.push(start.elapsed().as_nanos());
        r.digest = d;
        phase.ops = ops;
    }
    r.heap_bytes = heap_bytes();
    r.phases.push(phase);
    Ok(())
}

/// The titles of `--blobs`/`--snapshot`, read back as owned values.
fn titles(args: &Args) -> Result<Vec<Title>, Box<dyn Error>> {
    let state = super::load(args)?;
    let view = Model::<Title>::new()?.bind(&state);
    let mut titles = Vec::with_capacity(view.len());
    for title in view.all() {
        titles.push(title.read_owned()?);
    }
    Ok(titles)
}

/// The number of records of every type of `state`, summed: the digest of
/// the populate workloads, the same for both.
fn records(state: &WriteState) -> u64 {
    state
        .schemas()
        .iter()
        .map(|s| state.populated_count(s.name()).unwrap_or(0) as u64)
        .sum()
}

/// `populate-typed` (`by_position` false) and `populate-by-position`: adds
/// the snapshot's titles, single-threaded, to a fresh write state per
/// iteration, whose types are registered before the clock starts.
pub(super) fn populate(
    args: &Args,
    iterations: usize,
    by_position: bool,
    r: &mut BenchResult,
) -> Result<(), Box<dyn Error>> {
    let titles = titles(args)?;
    let mut phase = Phase {
        name: "populate",
        ops: titles.len() as u64,
        ns: Vec::with_capacity(iterations),
    };
    let mut state = None;
    for _ in 0..iterations {
        drop(state.take());
        let fresh = WriteState::new();
        fresh.register::<Title>()?;
        let handles = Handles::new(&fresh)?;
        let start = Instant::now();
        {
            let mut writer = fresh.writer();
            if by_position {
                let mut scratch = Scratch::default();
                for title in std::hint::black_box(&titles) {
                    handles.add_title(&mut writer, &mut scratch, title)?;
                }
            } else {
                for title in std::hint::black_box(&titles) {
                    writer.add(title)?;
                }
            }
        }
        phase.ns.push(start.elapsed().as_nanos());
        r.digest = records(&fresh);
        state = Some(fresh);
    }
    r.heap_bytes = heap_bytes();
    r.phases.push(phase);
    Ok(())
}

/// The catalog's types in a write state, for adding by position. The field
/// positions are those of the catalog's schemas, checked once.
struct Handles {
    title: ObjectType,
    string: ObjectType,
    studio: ObjectType,
    credit: ObjectType,
    person: ObjectType,
    credits: ListType,
    genres: SetType,
    attributes: MapType,
}

/// The buffers of the collections being added.
#[derive(Default)]
struct Scratch {
    elements: Vec<Ordinal>,
    entries: Vec<(Ordinal, Ordinal)>,
}

impl Handles {
    fn new(state: &WriteState) -> Result<Handles, Box<dyn Error>> {
        let title = state.object_type("Title")?;
        let fields: Vec<&str> = title.schema().fields().iter().map(|f| f.name()).collect();
        if fields
            != [
                "id",
                "name",
                "year",
                "rating",
                "score",
                "released",
                "studio",
                "credits",
                "genres",
                "attributes",
                "artwork",
            ]
        {
            return Err(format!("unexpected Title fields {fields:?}").into());
        }
        Ok(Handles {
            title,
            string: state.object_type("String")?,
            studio: state.object_type("Studio")?,
            credit: state.object_type("Credit")?,
            person: state.object_type("Person")?,
            credits: state.list_type("ListOfCredit")?,
            genres: state.set_type("SetOfString")?,
            attributes: state.map_type("MapOfStringToString")?,
        })
    }

    fn add_string(&self, w: &mut Writer<'_>, s: &HString) -> Result<Ordinal, write::Error> {
        w.object(&self.string).set_str(0, &s.value).add()
    }

    fn add_title(
        &self,
        w: &mut Writer<'_>,
        scratch: &mut Scratch,
        t: &Title,
    ) -> Result<Ordinal, write::Error> {
        // The referenced records first, then the title.
        let name = self.add_string(w, &t.name)?;
        let studio = match &t.studio {
            Some(s) => {
                let name = self.add_string(w, &s.name)?;
                let country = s
                    .country
                    .as_ref()
                    .map(|c| self.add_string(w, c))
                    .transpose()?;
                let mut record = w.object(&self.studio);
                record.set_ref(0, name);
                if let Some(country) = country {
                    record.set_ref(1, country);
                }
                Some(record.add()?)
            }
            None => None,
        };
        let credits = match &t.credits {
            Some(credits) => {
                scratch.elements.clear();
                for c in credits {
                    let person_name = self.add_string(w, &c.person.name)?;
                    let mut person = w.object(&self.person);
                    person.set_ref(0, person_name);
                    if let Some(born) = c.person.born {
                        person.set_int(1, born);
                    }
                    let person = person.add()?;
                    let role = c.role.as_ref().map(|r| self.add_string(w, r)).transpose()?;
                    let mut credit = w.object(&self.credit);
                    credit.set_ref(0, person);
                    if let Some(role) = role {
                        credit.set_ref(1, role);
                    }
                    if let Some(billing) = c.billing {
                        credit.set_int(2, billing);
                    }
                    scratch.elements.push(credit.add()?);
                }
                Some(w.add_list(&self.credits, &scratch.elements)?)
            }
            None => None,
        };
        let genres = match &t.genres {
            Some(genres) => {
                scratch.elements.clear();
                for g in genres {
                    let g = self.add_string(w, g)?;
                    scratch.elements.push(g);
                }
                Some(w.add_set(&self.genres, &scratch.elements)?)
            }
            None => None,
        };
        let attributes = match &t.attributes {
            Some(attributes) => {
                scratch.entries.clear();
                for (k, v) in attributes {
                    let k = self.add_string(w, k)?;
                    let v = self.add_string(w, v)?;
                    scratch.entries.push((k, v));
                }
                Some(w.add_map(&self.attributes, &scratch.entries)?)
            }
            None => None,
        };
        let mut record = w.object(&self.title);
        record.set_long(0, t.id).set_ref(1, name);
        if let Some(year) = t.year {
            record.set_int(2, year);
        }
        if let Some(rating) = t.rating {
            record.set_float(3, rating);
        }
        if let Some(score) = t.score {
            record.set_double(4, score);
        }
        if let Some(released) = t.released {
            record.set_bool(5, released);
        }
        for (field, ordinal) in [(6, studio), (7, credits), (8, genres), (9, attributes)] {
            if let Some(ordinal) = ordinal {
                record.set_ref(field, ordinal);
            }
        }
        if let Some(artwork) = &t.artwork {
            record.set_bytes(10, artwork);
        }
        record.add()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use hollow_native::model::PrimaryKeyIndex;

    use super::*;
    use crate::alloc::thread_allocations;
    use crate::digest;

    /// A small catalog with every field, nulls, shared and empty records,
    /// from a fixed seed.
    fn catalog() -> Vec<Title> {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let hs = |s: String| HString { value: s };
        (0..200)
            .map(|id| {
                let credits = (0..next(4))
                    .map(|_| Credit {
                        person: Person {
                            name: hs(format!("person {}", next(50))),
                            born: (next(5) > 0).then(|| 1900 + next(100) as i32),
                        },
                        role: (next(3) > 0).then(|| hs(format!("role {}", next(5)))),
                        billing: (next(4) > 0).then(|| next(10) as i32),
                    })
                    .collect();
                Title {
                    id,
                    name: hs(format!("title {id} ✓")),
                    year: (next(10) > 0).then(|| 1950 + next(70) as i32),
                    rating: (next(10) > 0).then(|| next(100) as f32 / 10.0),
                    score: (next(10) > 0).then(|| next(1000) as f64 / 7.0),
                    released: (next(10) > 0).then(|| next(2) == 0),
                    studio: (next(5) > 0).then(|| Studio {
                        name: hs(format!("studio {}", next(4))),
                        country: (next(2) == 0).then(|| hs("FR".into())),
                    }),
                    credits: (next(8) > 0).then_some(credits),
                    genres: (next(8) > 0).then(|| {
                        (0..next(3))
                            .map(|_| hs(format!("genre {}", next(6))))
                            .collect::<HashSet<_>>()
                    }),
                    attributes: (next(8) > 0).then(|| {
                        (0..next(3))
                            .map(|_| (hs(format!("k{}", next(4))), hs(format!("v{}", next(9)))))
                            .collect::<HashMap<_, _>>()
                    }),
                    artwork: (next(4) > 0).then(|| vec![1; next(5) as usize]),
                }
            })
            .collect()
    }

    fn snapshot(state: &mut WriteState) -> ReadState {
        let mut blob = Vec::new();
        state.write_snapshot(&mut blob).unwrap();
        ReadState::read_snapshot(&blob[..]).unwrap()
    }

    /// Both populates give the same state, whose typed digest is the
    /// by-position one, and which reads back as the values added.
    #[test]
    fn typed_and_by_position_agree() {
        let titles = catalog();
        let typed = WriteState::new();
        let by_position = WriteState::new();
        by_position.register::<Title>().unwrap();
        let handles = Handles::new(&by_position).unwrap();
        {
            let (mut a, mut b) = (typed.writer(), by_position.writer());
            let mut scratch = Scratch::default();
            for t in &titles {
                a.add(t).unwrap();
                handles.add_title(&mut b, &mut scratch, t).unwrap();
            }
        }
        let (mut typed, mut by_position) = (typed, by_position);
        let (a, b) = (snapshot(&mut typed), snapshot(&mut by_position));
        let models = CatalogModels::new().unwrap();
        let typed_digest = read_all_typed(&models.bind(&a));
        assert_eq!(typed_digest, digest::read_all(&a));
        assert_eq!(read_all_typed(&models.bind(&b)), digest::read_all(&b));
        let view = Model::<Title>::new().unwrap().bind(&a);
        let back: Vec<Title> = view.all().map(|t| t.read_owned().unwrap()).collect();
        let mut sorted = back;
        sorted.sort_by_key(|t| t.id);
        assert_eq!(sorted, titles);
    }

    /// A typed read, a typed index lookup and an add of values already in
    /// the state allocate nothing.
    #[test]
    fn typed_reads_lookups_and_repeated_adds_allocate_nothing() {
        let titles = catalog();
        let mut state = WriteState::new();
        {
            let mut writer = state.writer();
            for t in &titles {
                writer.add(t).unwrap();
            }
            // The same values again: every record is found, none stored.
            let before = thread_allocations();
            for t in &titles {
                writer.add(t).unwrap();
            }
            assert_eq!(thread_allocations() - before, 0, "repeated adds allocated");
        }
        let read = snapshot(&mut state);
        let views = CatalogModels::new().unwrap().bind(&read);
        let index = PrimaryKeyIndex::new(&Model::<Title>::new().unwrap(), &read).unwrap();

        let before = thread_allocations();
        let digest = read_all_typed(&views);
        let mut found = 0;
        for id in 0..300 {
            if let Some(title) = index.find(id) {
                found += 1;
                assert_eq!(title.id(), Some(id));
                let _ = title.genres().map(|g| g.find("genre 1"));
            }
        }
        assert_eq!(thread_allocations() - before, 0, "typed reads allocated");
        assert_eq!(found, 200);
        assert_eq!(digest, digest::read_all(&read));
    }
}
