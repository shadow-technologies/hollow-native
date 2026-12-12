# Validate

A producer can check each new state before consumers see it. This page shows
how to write a validator in Go, which validators ship with the module, how to
read the results of a cycle that failed, and how the integrity check is
configured. After it you can stop a bad state, say one that lost half its
records, from being announced.
{ .hn-lead }

## When validation runs

Validators run after the producer has published the new state's blobs and
checked their integrity, and before it announces the version
([Validation](../concepts/validation.md) explains the order and what a
validator sees). A failed validation fails the cycle: `RunCycle` returns an
error, the version is not announced, and the producer withdraws the cycle's
blobs if its publisher implements `producer.Withdrawer`, or leaves them for
you to load and inspect otherwise ([Rolling back](produce.md#rolling-back)).

## Writing a validator

A validator implements [`producer.Validator`][producer.Validator]: a `Name`,
and a `Validate` method that receives the new state as a
[`producer.ReadState`][producer.ReadState] and returns a
[`producer.ValidationResult`][producer.ValidationResult]. The state's engine
can be read with the generated API like any consumer's:

```go
// TitleValidator fails a cycle in which a movie has no title.
type TitleValidator struct{}

func (TitleValidator) Name() string { return "TitleValidator" }

func (v TitleValidator) Validate(ctx context.Context, state *producer.ReadState) producer.ValidationResult {
	result := producer.NewValidationResult(v.Name())
	movieAPI := movieapi.NewMovieAPI(*state.Engine)
	var untitled []int64
	for movie := range movieAPI.AllMovie() {
		if title, ok := movie.Title(); !ok || title == "" {
			id, _ := movie.ID()
			untitled = append(untitled, id)
		}
	}
	if len(untitled) > 0 {
		return result.Detail("ids", fmt.Sprint(untitled)).Failed("movies without a title")
	}
	return result.Passed()
}
```

* [`producer.NewValidationResult`][producer.NewValidationResult] starts a
  result for the validator's name; `Detail` adds named values that help
  whoever investigates a failure, and `Passed`, `Failed` or `Error` finishes
  it. `Error` is for a validator that could not perform its check.
* The name should identify the validator and what it checks, so that two
  instances of one validator for different types report different names.
* A validator that panics is reported as a result of type `ERROR` holding
  the panic, as Java reports a validator that throws.
* The state belongs to the producer, which keeps using it after the cycle:
  do not keep it, or anything read from it, beyond the call.

For a check that fits in a function,
[`producer.NamedValidator`][producer.NamedValidator] turns a function that
returns an error into a validator, which fails with the error's text as its
message.

## Registering validators

Validators are passed with `producer.WithValidator`, or added later with
`AddListener`. They run in the order they were added, and every one runs even
after one has failed, so that a cycle reports all its problems at once:

```go
func newValidatedProducer(publisher producer.Publisher) (*producer.Producer, error) {
	duplicates, err := validation.NewDuplicateDataDetectionValidatorForStruct(Movie{})
	if err != nil {
		return nil, err
	}
	variance, err := validation.NewRecordCountVarianceValidator("Movie", 50)
	if err != nil {
		return nil, err
	}
	releaseYearUnchanged := validation.NewObjectModificationValidator("Movie",
		func(old, new movieapi.Movie) bool {
			oldYear, _ := old.ReleaseYear()
			newYear, _ := new.ReleaseYear()
			return oldYear == newYear
		},
		movieapi.NewMovieAPI,
		(*movieapi.MovieAPI).Movie)

	return producer.New(publisher, producer.WithValidator(
		duplicates,
		variance,
		validation.NewMinimumRecordCountValidator("Movie", 1),
		validation.NewNullPrimaryKeyFieldValidator("Movie"),
		releaseYearUnchanged,
		TitleValidator{},
	))
}
```

## The shipped validators

Package [`validation`][validation] has the validators Java's producer ships.
They pass and fail where Java's do and report the same names, messages and
details, so alerts keyed on them work for either implementation.

| Validator | Fails a cycle when |
| --- | --- |
| [`DuplicateDataDetectionValidator`][validation.DuplicateDataDetectionValidator] | Two or more records of a type have the same primary key (or the same values of given field paths). |
| [`RecordCountVarianceValidator`][validation.RecordCountVarianceValidator] | A type's record count changes from the previous cycle by more than a percentage, either way. |
| [`RecordCountPercentChangeValidator`][validation.RecordCountPercentChangeValidator] | The records a cycle adds, removes or updates exceed a fraction of the previous count. |
| [`MinimumRecordCountValidator`][validation.MinimumRecordCountValidator] | A type has fewer records than a threshold. |
| [`NullPrimaryKeyFieldValidator`][validation.NullPrimaryKeyFieldValidator] | A record has a null primary key field, or a null reference on the way to one. |
| [`ObjectModificationValidator`][validation.ObjectModificationValidator] | A function you give rejects a record's previous and new version. |

Notes on using them:

* `NewDuplicateDataDetectionValidatorForStruct` and
  `NewNullPrimaryKeyFieldValidatorForStruct` take the key from the struct's
  `key` tags. `validation.AddValidatorsForSchemaWithPrimaryKey(p)` adds a
  duplicate detector for every type of the data model with a primary key.
* The duplicate detector indexes the whole type every cycle. With
  `validation.WithIncremental` it keeps an index between cycles and checks
  only the records a cycle adds, which costs time in proportion to the
  change rather than to the type.
* The record count validators pass on the first cycle of a delta chain,
  which has no previous count to compare with. The dynamic constructors
  (`NewDynamicRecordCountVarianceValidator`,
  `NewDynamicMinimumRecordCountValidator`) read their threshold from a
  function at every cycle, so it can come from live configuration. At their
  edges they behave as Java's: a variance allowance that turns negative
  fails every check, a NaN one passes every check, and a NaN
  `RecordCountPercentChangeThreshold` fails every check.
* A failed null primary key check, or a failed incremental duplicate check,
  lists at most ten keys, in the order Java's `HashMap` iterates them, so
  the message, and which keys it shows when there are more, is Java's.

!!! differs "Differs from Java"
    The order of the keys listed differs from Java's where it cannot be
    reproduced: within a bucket of nine keys or more in a table of 64
    buckets or more (a tree in Java), and for keys with a `bytes` field,
    which Java hashes by identity. The keys shown may then differ when more
    than ten are found.
* `ObjectModificationValidator` compares records with the same primary key
  that a cycle modified, reading the old version from the previous state and
  the new one from the new state. It takes the generated API's constructor
  and a function from an ordinal to a record; the method expression
  `(*movieapi.MovieAPI).Movie` is one.

## When a cycle fails validation

`RunCycle` returns an error wrapping a
[`producer.ValidationStatusError`][producer.ValidationStatusError], which
holds every validator's result:

```go
func reportValidation(w io.Writer, err error) {
	var failed *producer.ValidationStatusError
	if !errors.As(err, &failed) {
		return
	}
	for _, result := range failed.Status.Results {
		if !result.Passed() {
			fmt.Fprintln(w, result.Type, result.Name, "-", result.Message)
		}
	}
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
same alert rules match results from Go and Java producers.

A `ValidationStatusListener` receives the same status for every cycle that
runs its validators, failed or not; [Produce](produce.md#listeners)
lists the listener interfaces.

## Listening to other stages

A validator can implement other listener interfaces too, and receives their
events once it is registered. A validator that implements
[`producer.CycleListener`][producer.CycleListener] can, for example, load its
configuration in `OnCycleStart` and keep it fixed for the rest of the cycle.
The duplicate detector uses these events to keep its incremental index in
step with the announced state.

## Skipping validation

`producer.WithSkipValidation(func() bool)` is consulted at every cycle; when
it returns true, the cycle runs no validator at all. It can serve as an
operational switch, for example to publish an intended large change that a
record count validator would reject.

## The integrity check

Before the validators run, the producer checks the integrity of what it
published: it reads the new snapshot, applies the delta to the previous state
and the reverse delta to the new one, and compares their checksums. When the
data model changed between the two states, the checksums cover what they
have in common, as Java's do: an object type over the fields both schemas
have, and a list, set or map type only when its schema did not change. A
mismatch, which would mean a bug, fails the cycle with an error for which
`producer.IsIntegrityCheckFailure` reports true. The check is on by default;
`producer.WithIntegrityCheck(false)` turns it off, and
`producer.WithTypeResharding` requires it.
