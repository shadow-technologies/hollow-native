# Validate

A producer can check each new state before consumers see it. This page shows
how to write a validator in Rust, which validators ship with the crate, how
to read the results of a cycle that failed, and how the integrity check is
configured. After it you can stop a bad state, say one that lost half its
records, from being announced.
{ .hn-lead }

## When validation runs

Validators run after the producer has published the new state's blobs and
checked their integrity, and before it announces the version
([Validation](../concepts/validation.md) explains the order and what a
validator sees). A failed validation fails the cycle: `run_cycle` returns
`producer::Error::Validation`, the version is not announced, and the
producer withdraws the cycle's blobs through its publisher
([Rolling back](produce.md#rolling-back)).

## Writing a validator

A validator implements [`Validator`][hollow_native::producer::validation::Validator]:
a `name`, and a `validate` method that receives the new state as a
[`ProducedState`][hollow_native::producer::ProducedState] (its version, its
`ReadState`, and the previous version's) and returns a
[`ValidationResult`][hollow_native::producer::validation::ValidationResult].
The state can be read through a typed view like any consumer's:

```rust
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
```

* [`ValidationResult::builder`][hollow_native::producer::validation::ValidationResult::builder]
  starts a result for the validator's name; `detail` adds named values that
  help whoever investigates a failure, and `passed`, `failed` or `error`
  finishes it. `error` is for a validator that could not perform its check.
* The name should identify the validator and what it checks, so that two
  instances of one validator for different types report different names.
* A validator that panics is reported as a result whose outcome is
  `ERROR`, holding the panic's message, as Java reports a validator that
  throws (when the program unwinds on panic).
* Validators run on the cycle's thread and take `&self`; one that keeps
  state between cycles uses a `Mutex` or atomics. The state it is given is
  the producer's: it may clone it (a cheap, immutable value), but sees the
  next cycle's only in the next call.

For a check that fits in a function,
[`validation::from_fn`][hollow_native::producer::validation::from_fn] turns a
function that returns a `Result` into a validator, which fails with the
error's text as its message:

```rust
fn has_movies() -> impl Validator {
    validation::from_fn("HasMovies", |produced| {
        match produced.state.type_state("Movie") {
            Some(movies) if !movies.populated_ordinals().is_empty() => Ok(()),
            _ => Err("no movies"),
        }
    })
}
```

## Registering validators

Validators are given to the builder with `validator`, or added later with
`Producer::add_validator` (and removed with `remove_listener`). They run in
the order they were added, and every one runs even after one has failed, so
that a cycle reports all its problems at once:

```rust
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
```

## The shipped validators

The module [`producer::validation`][hollow_native::producer::validation] has
the validators Java's producer ships. They pass and fail where Java's do and
report the same names, messages and details, which the crate's tests check
line by line against the output of Java's own validators, so alerts keyed
on them work for either implementation.

| Validator | Fails a cycle when |
| --- | --- |
| [`DuplicateDataDetectionValidator`][hollow_native::producer::validation::DuplicateDataDetectionValidator] | Two or more records of a type have the same primary key (or the same values of given field paths). |
| [`RecordCountVarianceValidator`][hollow_native::producer::validation::RecordCountVarianceValidator] | A type's record count changes from the previous cycle by more than a percentage, either way. |
| [`RecordCountPercentChangeValidator`][hollow_native::producer::validation::RecordCountPercentChangeValidator] | The records a cycle adds, removes or updates exceed fractions of the previous count. |
| [`MinimumRecordCountValidator`][hollow_native::producer::validation::MinimumRecordCountValidator] | A type has fewer records than a threshold. |
| [`NullPrimaryKeyFieldValidator`][hollow_native::producer::validation::NullPrimaryKeyFieldValidator] | A record has a null primary key field, or a null reference on the way to one. |
| [`ObjectModificationValidator`][hollow_native::producer::validation::ObjectModificationValidator] | A function you give rejects a record's previous and new version. |

Notes on using them:

* `DuplicateDataDetectionValidator::new` and `NullPrimaryKeyFieldValidator::new`
  take the key from the type's schema; `field_paths` checks other paths.
  `DuplicateDataDetectionValidator::add_for_primary_keys(&mut producer)`
  adds a duplicate detector for every type of the data model with a primary
  key (Java's `addValidatorsForSchemaWithPrimaryKey`).
* The duplicate detector indexes the whole type every cycle. With
  `incremental(|| true)` it keeps an index between cycles, following them as
  a listener, and checks only the records a cycle adds, which costs time in
  proportion to the change rather than to the type.
* The validators that compare a state with the previous one pass on the
  first cycle of a delta chain, which has nothing to compare with. The
  `dynamic` constructors of the record count validators, and the fractions
  of `RecordCountPercentChangeValidator` (a
  [`PercentChangeThreshold`][hollow_native::producer::validation::PercentChangeThreshold]),
  read their threshold from a function at every cycle, so it can come from
  live configuration. A threshold out of range when the validator is built
  (a negative variance, a fraction outside 0 to 1) is an error, as Java's
  constructors throw; values read later are used as they come, as in Java
  (a negative variance then fails every cycle).
* `ObjectModificationValidator` compares the records of a type that a
  cycle modified (removed and added again with the same primary key),
  reading the old version from the previous state and the new one from the
  new state, through the type's typed view: the function compares two
  handles.

## When a cycle fails validation

`run_cycle` returns [`producer::Error::Validation`][hollow_native::producer::Error::Validation],
which holds a [`ValidationStatus`][hollow_native::producer::validation::ValidationStatus]
with every validator's result, the passed ones included:

```rust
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
```

A cycle that adds a second record with id 3, changes a release year, adds a
movie without a title, and so grows the type from three to five records,
fails four validators:

```text title="Output"
FAILED com.netflix.hollow.api.producer.validation.DuplicateDataDetectionValidator_Movie - Duplicate keys found for type Movie. Primarykey in schema is [id]. Duplicate IDs are: [3] (count=2) ... (1 distinct keys that each have duplicate records affecting 2 records; showing at most 10 keys)
FAILED com.netflix.hollow.api.producer.validation.RecordCountVarianceValidator_Movie - Record count validation for type Movie has failed as actual change percent 66.666664 is greater than allowed change percent 50.0.
FAILED ObjectModificationValidator_Movie - Validation failed for candidate key
FAILED TitleValidator - movies without a title
```

The names of the shipped validators are Java's, class name included, so the
same alert rules match results from Rust, Go and Java producers.

A listener's `validation_started` and `validation_completed` receive the same
status for every cycle that runs its validators, failed or not (Java's
`ValidationStatusListener`); [Produce](produce.md#listeners) lists the
listener events.

## Listening to other stages

A validator can also be told of the producer's other stages:
[`Validator::listener`][hollow_native::producer::validation::Validator::listener]
returns the [`Listener`][hollow_native::producer::Listener] it also is, and
the producer then sends it every event, as Java does with a validator that
implements listener interfaces. A validator can, for example, load its
configuration in `cycle_started` and keep it fixed for the rest of the
cycle. The duplicate detector uses these events to keep its incremental
index in step with the announced state.

## Skipping validation

`ProducerBuilder::skip_validation` takes a function that is consulted at
the start of every cycle's validation; when it returns `true`, no validator
runs and no validation event is sent for that cycle (Java's
`withSkipValidation`). It serves as an operational switch, for example to
publish an intended large change that a record count validator would
reject, as `skip_validation` in the producer above does with an
`AtomicBool`.

## The integrity check

Before the validators run, the producer checks the integrity of what it
published: it reads the new state back (from its snapshot, or the previous
state with the delta applied when no snapshot is due), applies the reverse
delta to it, and compares checksums with the states the delta should lead
from and to. A mismatch, which would mean a bug, fails the cycle with
`producer::Error::IntegrityCheck` (Java's `ChecksumValidationException`),
and the cycle's blobs are withdrawn. The check is on by default;
`ProducerBuilder::integrity_check(false)` turns it off, and
`type_resharding` requires it. The check reads the state with the blobs it
published, so it also validates the producer's compressor.
