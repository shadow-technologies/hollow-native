// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/validate.md`: validators, the shipped ones,
//! and reading the results of a cycle that failed.

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hollow_native::model::Model;
use hollow_native::producer::validation::{
    self, DuplicateDataDetectionValidator, MinimumRecordCountValidator,
    NullPrimaryKeyFieldValidator, ObjectModificationValidator, RecordCountVarianceValidator,
    ValidationResult, Validator,
};
use hollow_native::producer::{self, ProducedState, Producer, Publisher};

use crate::movie::{Movie, MovieRef};

/// Fails a cycle in which a movie has no title, reading the produced state
/// through the model's typed view.
struct TitleValidator {
    movies: Model<Movie>,
}

impl Validator for TitleValidator {
    fn name(&self) -> &str {
        "TitleValidator"
    }

    fn validate(&self, produced: &ProducedState<'_>) -> ValidationResult {
        let view = self.movies.bind(produced.state);
        let untitled: Vec<i64> = view
            .all()
            .filter(|movie| movie.title().is_none_or(|t| t.is_empty()))
            .filter_map(|movie| movie.id())
            .collect();
        let result = ValidationResult::builder(self.name());
        if untitled.is_empty() {
            result.passed()
        } else {
            result
                .detail("ids", format!("{untitled:?}"))
                .failed("movies without a title")
        }
    }
}

fn new_validated_producer(
    publisher: impl Publisher + 'static,
    skip_validation: Arc<AtomicBool>,
) -> Result<Producer, Box<dyn std::error::Error>> {
    let movies = Model::<Movie>::new()?;
    let release_year_unchanged =
        ObjectModificationValidator::new(movies.clone(), |old: MovieRef<'_>, new: MovieRef<'_>| {
            old.release_year() == new.release_year()
        });
    let mut producer = Producer::builder(publisher)
        .validator(DuplicateDataDetectionValidator::new("Movie"))
        .validator(RecordCountVarianceValidator::new("Movie", 50.0)?)
        .validator(MinimumRecordCountValidator::new("Movie", 1))
        .validator(NullPrimaryKeyFieldValidator::new("Movie"))
        .validator(release_year_unchanged)
        .validator(TitleValidator { movies })
        .skip_validation(move || skip_validation.load(Ordering::Relaxed))
        .build()?;
    producer.initialize_data_model_for::<Movie>()?;
    Ok(producer)
}

fn has_movies() -> impl Validator {
    validation::from_fn("HasMovies", |produced| {
        match produced.state.type_state("Movie") {
            Some(movies) if !movies.populated_ordinals().is_empty() => Ok(()),
            _ => Err("no movies"),
        }
    })
}

fn report_validation(out: &mut impl Write, err: &producer::Error) -> std::io::Result<()> {
    let producer::Error::Validation(status) = err else {
        return Ok(());
    };
    for result in status.results().iter().filter(|r| !r.is_passed()) {
        let message = result.message().unwrap_or_default();
        writeln!(out, "{} {} - {message}", result.outcome(), result.name())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use hollow_native::producer::InMemoryPublisher;
    use hollow_native::write;

    use super::*;
    use crate::testing::check_output;

    fn movie(id: i64, title: &str, year: i32) -> Movie {
        Movie {
            id,
            title: title.into(),
            release_year: year,
            actors: HashSet::new(),
        }
    }

    fn cycle(producer: &mut Producer, movies: &[Movie]) -> Result<Option<i64>, producer::Error> {
        producer.run_cycle(|cycle| {
            let mut writer = cycle.writer();
            for m in movies {
                writer.add(m)?;
            }
            Ok::<(), write::Error>(())
        })
    }

    #[test]
    fn validate() {
        let skip = Arc::new(AtomicBool::new(false));
        let mut producer =
            new_validated_producer(InMemoryPublisher::new(), Arc::clone(&skip)).unwrap();
        producer.add_validator(has_movies());
        let first = [
            movie(1, "The Matrix", 1999),
            movie(2, "Beasts of No Nation", 2015),
            movie(3, "Pulp Fiction", 1994),
        ];
        let announced = cycle(&mut producer, &first).unwrap();
        let bad = [
            movie(1, "The Matrix", 1999),
            movie(2, "Beasts of No Nation", 2016), // the release year changed
            movie(3, "Pulp Fiction", 1994),
            movie(3, "Pulp Fiction (re-release)", 1994), // a second id 3
            movie(4, "", 2010),                          // no title
        ];
        let err = cycle(&mut producer, &bad).unwrap_err();
        assert_eq!(producer.version(), announced);
        let mut out = Vec::new();
        report_validation(&mut out, &err).unwrap();
        check_output("validate", &String::from_utf8(out).unwrap());

        // An operational switch: the same cycle with validation skipped.
        skip.store(true, Ordering::Relaxed);
        assert!(cycle(&mut producer, &bad).is_ok());
    }
}
