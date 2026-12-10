// SPDX-License-Identifier: Apache-2.0

// Package validation holds the validators Java's Hollow producer ships, in
// com.netflix.hollow.api.producer.validation. A validator checks each state
// a producer publishes before it is announced, and fails the cycle when the
// state looks wrong, so that a bad data set never reaches consumers.
//
// Each validator is a [producer.Validator]. Add it to a producer with
// [producer.WithValidator] or [producer.Producer.AddListener]:
//
//	dups, err := validation.NewDuplicateDataDetectionValidatorForStruct(Movie{})
//	...
//	p, err := producer.New(publisher,
//		producer.WithValidator(dups, validation.NewMinimumRecordCountValidator("Movie", 1000)))
//
// # The validators
//
//   - [DuplicateDataDetectionValidator]: two records of a type have the same
//     primary key. [AddValidatorsForSchemaWithPrimaryKey] adds one for every
//     type with a primary key.
//   - [NullPrimaryKeyFieldValidator]: a record has a null in a field of its
//     primary key, so it cannot be found by its key.
//   - [MinimumRecordCountValidator]: a type holds fewer records than a
//     threshold.
//   - [RecordCountVarianceValidator]: the number of records of a type
//     changed by more than a percentage since the previous cycle.
//   - [RecordCountPercentChangeValidator]: a cycle added, removed or updated
//     too large a fraction of a type's records.
//   - [ObjectModificationValidator]: a function given the previous and new
//     versions of each modified record rejects one.
//
// The validators that compare a state with the previous one pass on the
// first cycle of a delta chain, when there is nothing to compare with.
//
// # Compatibility with Java
//
// The validators pass and fail where Java's do, and report the same names,
// messages and details, so that alerts and dashboards keyed on them see the
// same results from either implementation. Where Java reports keys in the
// order of its primary key index's hash table, these report them in ordinal
// order. Where Java's validators fail with an exception (a null key value
// Java's index cannot look up, say), these return an error result without
// details, as Java's producer builds from the exception, with a message
// that says what is wrong.
//
// # Concurrency
//
// A producer calls its validators one at a time, from the cycle's
// goroutine. A validator keeps no state between cycles except
// [DuplicateDataDetectionValidator] in incremental mode, which must not be
// shared by producers that run cycles concurrently. Thresholds given as
// functions are called at every validation, from the cycle's goroutine.
package validation
