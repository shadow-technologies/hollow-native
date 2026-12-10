// SPDX-License-Identifier: Apache-2.0

package validation_test

import (
	"context"
	"errors"
	"fmt"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/producer/validation"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// Integer is the type of Java's MinimumRecordCountValidatorTest records.
type Integer struct {
	Value int32 `hollow:"value"`
}

func integers(n int) func(*producer.WriteState) error {
	return func(s *producer.WriteState) error {
		for i := range n {
			if _, err := s.Add(Integer{int32(i)}); err != nil {
				return err
			}
		}
		return nil
	}
}

func onlyResult(t *testing.T, status producer.ValidationStatus) producer.ValidationResult {
	t.Helper()
	if len(status.Results) != 1 {
		t.Fatalf("%d results, want 1: %v", len(status.Results), status.Results)
	}
	return status.Results[0]
}

// Java's MinimumRecordCountValidatorTest.

func TestMinimumRecordCountPassesAtOrAboveThreshold(t *testing.T) {
	for _, c := range []struct{ records, threshold int }{{1000, 500}, {10, 10}} {
		p := newProducer(t, producer.NewInMemoryPublisher(),
			producer.WithValidator(validation.NewMinimumRecordCountValidator("Integer", c.threshold)))
		mustCycle(t, p, integers(c.records))
	}
}

func TestMinimumRecordCountInvalidThreshold(t *testing.T) {
	for _, c := range []struct {
		threshold func() (int, bool)
		shown     string
	}{
		{func() (int, bool) { return 0, false }, "null"},
		{func() (int, bool) { return -1, true }, "-1"},
		{func() (int, bool) { return 1<<29 + 1, true }, "536870913"},
	} {
		p := newProducer(t, producer.NewInMemoryPublisher(),
			producer.WithValidator(validation.NewDynamicMinimumRecordCountValidator("Integer", c.threshold)))
		r := onlyResult(t, failedStatus(t, p, integers(5)))
		want := "Minimum record count validation for type Integer has failed due to invalid threshold: " + c.shown
		if r.Type != producer.ValidationResultError || r.Message != want {
			t.Fatalf("result %v %q, want an error %q", r.Type, r.Message, want)
		}
	}
}

func TestMinimumRecordCountThresholdBreached(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(),
		producer.WithValidator(validation.NewMinimumRecordCountValidator("Integer", 6)))
	r := onlyResult(t, failedStatus(t, p, integers(5)))
	if want := "Minimum record count validation for type Integer has failed since the record count 5 is less than the configured threshold of 6"; r.Message != want {
		t.Fatalf("message %q", r.Message)
	}
	if r.Name != "MinimumRecordCountValidator_Integer" || r.Details["RecordCount"] != "5" || r.Details["AllowableMinRecordCount"] != "6" {
		t.Fatalf("result %v", r)
	}
}

// Java's NullPrimaryKeyFieldValidatorTest.

type TypeWithSinglePrimaryKey struct {
	ID *int32 `hollow:"id,key,inline"`
}

type TypeWithMultiplePrimaryKeys struct {
	ID   *int32  `hollow:"id,key,inline"`
	Name *string `hollow:"name,key,inline"`
}

type TypeWithoutPrimaryKey struct {
	ID *int32 `hollow:"id,inline"`
}

type TypeWithNullablePrimaryKeyAndData struct {
	ID   *int32 `hollow:"id,key,inline"`
	Data string `hollow:"data,inline"`
}

func ptr[T any](v T) *T { return &v }

func nullPKFor(t *testing.T, prototype any) *validation.NullPrimaryKeyFieldValidator {
	t.Helper()
	v, err := validation.NewNullPrimaryKeyFieldValidatorForStruct(prototype)
	if err != nil {
		t.Fatal(err)
	}
	return v
}

func TestNullPrimaryKeyValidKey(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(nullPKFor(t, TypeWithSinglePrimaryKey{})))
	mustCycle(t, p, add(TypeWithSinglePrimaryKey{ptr[int32](1)}))
}

func TestNullPrimaryKeyNoSchema(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(nullPKFor(t, TypeWithSinglePrimaryKey{})))
	r := onlyResult(t, failedStatus(t, p, func(s *producer.WriteState) error {
		_, err := s.Engine().AddString("hello")
		return err
	}))
	want := "NullPrimaryKeyFieldValidator defined for data type TypeWithSinglePrimaryKey but schema not found. " +
		"Please check that the HollowProducer is initialized with the data type's schema (see initializeDataModel)"
	if r.Type != producer.ValidationResultFailed || r.Message != want {
		t.Fatalf("result %v %q", r.Type, r.Message)
	}
}

func TestNullPrimaryKeyNoPrimaryKey(t *testing.T) {
	if _, err := validation.NewNullPrimaryKeyFieldValidatorForStruct(TypeWithoutPrimaryKey{}); err == nil {
		t.Fatal("a validator for a struct without a primary key was made")
	}
	p := newProducer(t, producer.NewInMemoryPublisher(),
		producer.WithValidator(validation.NewNullPrimaryKeyFieldValidator("TypeWithoutPrimaryKey")))
	r := onlyResult(t, failedStatus(t, p, add(TypeWithoutPrimaryKey{ptr[int32](1)})))
	if want := "NullPrimaryKeyFieldValidator defined but unable to find primary key for data type TypeWithoutPrimaryKey. Please check schema definition."; r.Message != want {
		t.Fatalf("message %q", r.Message)
	}
}

func TestNullPrimaryKeyNullSingleKey(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(nullPKFor(t, TypeWithSinglePrimaryKey{})))
	r := onlyResult(t, failedStatus(t, p, add(TypeWithSinglePrimaryKey{})))
	if want := "Null primary key fields found for type TypeWithSinglePrimaryKey. Primary Key in schema is [id]. Null records: [(ordinal=0, key=[null])]"; r.Message != want {
		t.Fatalf("message %q", r.Message)
	}
	if r.Details["FieldPaths"] != "[id]" || r.Details["Typename"] != "TypeWithSinglePrimaryKey" {
		t.Fatalf("details %v", r.Details)
	}
}

func TestNullPrimaryKeyNullMultiKeys(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(nullPKFor(t, TypeWithMultiplePrimaryKeys{})))
	r := onlyResult(t, failedStatus(t, p, add(TypeWithMultiplePrimaryKeys{ID: ptr[int32](1)})))
	if want := "Null primary key fields found for type TypeWithMultiplePrimaryKeys. Primary Key in schema is [id, name]. Null records: [(ordinal=0, key=[1, null])]"; r.Message != want {
		t.Fatalf("message %q", r.Message)
	}
}

// The key path goes through a reference (nested.id); Go's struct tags
// cannot declare such a key, so the data model is given as schemas, the
// ones Java's object mapper derives from the test's classes.
func TestNullPrimaryKeyNullNestedKey(t *testing.T) {
	model, err := schema.ParseAll(`
		TypeWithNestedPrimaryKey @PrimaryKey(nested.id) { TypeWithoutPrimaryKey nested; }
		TypeWithoutPrimaryKey { Integer id; }
		Integer { int value; }`)
	if err != nil {
		t.Fatal(err)
	}
	p := newProducer(t, producer.NewInMemoryPublisher(),
		producer.WithValidator(validation.NewNullPrimaryKeyFieldValidator("TypeWithNestedPrimaryKey")))
	if err := p.InitializeDataModel(model...); err != nil {
		t.Fatal(err)
	}
	want := "Null primary key fields found for type TypeWithNestedPrimaryKey. Primary Key in schema is [nested.id]. Null records: [(ordinal=0, key=[null])]"
	// The referenced record is null.
	r := onlyResult(t, failedStatus(t, p, func(s *producer.WriteState) error {
		_, err := s.Engine().Add("TypeWithNestedPrimaryKey", write.Record{})
		return err
	}))
	if r.Message != want {
		t.Fatalf("message %q", r.Message)
	}
	// The referenced record's key field is null.
	r = onlyResult(t, failedStatus(t, p, func(s *producer.WriteState) error {
		nested, err := s.Engine().Add("TypeWithoutPrimaryKey", write.Record{})
		if err != nil {
			return err
		}
		_, err = s.Engine().Add("TypeWithNestedPrimaryKey", write.Record{"nested": write.Ref(nested)})
		return err
	}))
	if r.Message != want {
		t.Fatalf("message %q", r.Message)
	}
}

func TestNullPrimaryKeyMessageIsTruncatedWhenThereAreManyNullKeys(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(nullPKFor(t, TypeWithNullablePrimaryKeyAndData{})))
	var recs []TypeWithNullablePrimaryKeyAndData
	for i := range 1000 {
		recs = append(recs, TypeWithNullablePrimaryKeyAndData{Data: fmt.Sprintf("data%d", i)})
	}
	requireContains(t, firstMessage(t, p, add(recs...)), "showing 100 of 1000 null keys")
}

// Java's RecordCountPercentChangeValidatorTests, with VarianceRecord (keyed
// by id and name) for its TypeWithPrimaryKey.

func percentChange(t *testing.T, th validation.RecordCountPercentChangeThreshold, updated, added, removed int) error {
	t.Helper()
	v, err := validation.NewRecordCountPercentChangeValidator("VarianceRecord", th)
	if err != nil {
		t.Fatal(err)
	}
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(v))
	var previous []VarianceRecord
	for i := range 5 {
		previous = append(previous, VarianceRecord{int32(i), "a", "aa"})
	}
	mustCycle(t, p, add(previous...))
	current := append([]VarianceRecord(nil), previous...)
	for i := range added {
		current = append(current, VarianceRecord{int32(i), fmt.Sprint(i), fmt.Sprint(i)})
	}
	current = current[removed:]
	for range updated {
		item := current[0]
		current = append(current[1:], VarianceRecord{item.ID, item.Name, "bb"})
	}
	_, err = p.RunCycle(context.Background(), add(current...))
	return err
}

func fraction(f float32) func() float32 { return func() float32 { return f } }

func percentChangeMessage(t *testing.T, err error) string {
	t.Helper()
	var verr *producer.ValidationStatusError
	if !errors.As(err, &verr) {
		t.Fatalf("cycle error = %v, want a validation failure", err)
	}
	msg := onlyResult(t, verr.Status).Message
	requireContains(t, msg, "'VarianceRecord' record count change exceeds threshold: ")
	return msg
}

func TestPercentChangePasses(t *testing.T) {
	th := validation.RecordCountPercentChangeThreshold{AddedPercentageThreshold: fraction(0.5)}
	if err := percentChange(t, th, 0, 0, 0); err != nil {
		t.Fatal(err)
	}
	// Removals are not checked without a removal threshold.
	if err := percentChange(t, th, 0, 0, 3); err != nil {
		t.Fatal(err)
	}
}

func TestPercentChangeAddedExceedsThreshold(t *testing.T) {
	msg := percentChangeMessage(t, percentChange(t, validation.RecordCountPercentChangeThreshold{AddedPercentageThreshold: fraction(0.5)}, 0, 4, 0))
	requireContains(t, msg, "added 80.00% > 50.00%")
}

func TestPercentChangeRemovedExceedsThreshold(t *testing.T) {
	msg := percentChangeMessage(t, percentChange(t, validation.RecordCountPercentChangeThreshold{RemovedPercentageThreshold: fraction(0.5)}, 0, 0, 4))
	requireContains(t, msg, "removed 80.00% > 50.00%")
}

func TestPercentChangeUpdatedExceedsThreshold(t *testing.T) {
	msg := percentChangeMessage(t, percentChange(t, validation.RecordCountPercentChangeThreshold{UpdatedPercentageThreshold: fraction(0.5)}, 4, 0, 0))
	requireContains(t, msg, "updated 80.00% > 50.00%")
}

func TestPercentChangeMultipleThresholdsExceeded(t *testing.T) {
	msg := percentChangeMessage(t, percentChange(t, validation.RecordCountPercentChangeThreshold{
		AddedPercentageThreshold: fraction(0.5), RemovedPercentageThreshold: fraction(0.3)}, 0, 4, 3))
	requireContains(t, msg, "added 80.00% > 50.00%, removed 60.00% > 30.00%")
}

func TestPercentChangeThresholdRange(t *testing.T) {
	for _, th := range []validation.RecordCountPercentChangeThreshold{
		{RemovedPercentageThreshold: fraction(1.5)},
		{UpdatedPercentageThreshold: fraction(-0.1)},
		{AddedPercentageThreshold: fraction(-1)},
	} {
		if _, err := validation.NewRecordCountPercentChangeValidator("VarianceRecord", th); err == nil {
			t.Errorf("threshold %+v accepted", th)
		}
	}
	if _, err := validation.NewRecordCountPercentChangeValidator("VarianceRecord",
		validation.RecordCountPercentChangeThreshold{AddedPercentageThreshold: fraction(3)}); err != nil {
		t.Errorf("an added threshold above 1 was rejected: %v", err)
	}
}

// Null keys in the incremental duplicate check (see index.UniqueKey.CheckKey).

type NullableKey struct {
	ID   *int32  `hollow:"id,key,inline"`
	Name *string `hollow:"name,inline"`
}

// A new record whose null INT key may duplicate an existing record's cannot
// be looked up in the previous state's index: the check errs, as Java's
// throws, rather than passing the record unchecked.
func TestDDDIncrementalNullKeyIsNotSilentlyMissed(t *testing.T) {
	v := validation.NewDuplicateDataDetectionValidator("NullableKey", validation.WithIncremental(func() bool { return true }))
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(v))
	a, b, c := NullableKey{nil, ptr("a")}, NullableKey{ptr[int32](1), ptr("b")}, NullableKey{nil, ptr("c")}
	mustCycle(t, p, add(a, b))
	r := onlyResult(t, failedStatus(t, p, add(a, b, c)))
	if r.Type != producer.ValidationResultError || !errors.Is(r.Err, index.ErrNullKeyValue) || len(r.Details) != 0 {
		t.Fatalf("result %v %q %v, want an error for the null key without details", r.Type, r.Message, r.Details)
	}
	// Two new records with the null key are duplicates of each other.
	d := NullableKey{nil, ptr("d")}
	r = onlyResult(t, failedStatus(t, p, add(a, b, c, d)))
	if r.Type != producer.ValidationResultFailed {
		t.Fatalf("result %v %q", r.Type, r.Message)
	}
	requireContains(t, r.Message, "Duplicate keys: [null] ...")
	// A full scan counts the duplicate null keys.
	full := validation.NewDuplicateDataDetectionValidator("NullableKey")
	p = newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(full))
	requireContains(t, firstMessage(t, p, add(a, b, c)), "Duplicate IDs are: [null] (count=2)")
}

// A null STRING key is looked up like any other value, in Java as in Go.
func TestDDDIncrementalNullStringKeyIsFound(t *testing.T) {
	v := validation.NewDuplicateDataDetectionValidator("NullableKey", validation.WithFieldPaths("name"),
		validation.WithIncremental(func() bool { return true }))
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(v))
	a, b := NullableKey{ptr[int32](1), ptr("a")}, NullableKey{ptr[int32](2), nil}
	mustCycle(t, p, add(a, b))
	msg := firstMessage(t, p, add(a, b, NullableKey{ptr[int32](3), nil}))
	requireContains(t, msg, "(delta check - exact counts available on snapshot cycles)")
	requireContains(t, msg, "Duplicate keys: [null] ...")
}

// A removed record whose null INT key cannot be looked up in the new state
// fails the modification check with an error (Java's throws), rather than
// being passed over unfiltered.
func TestObjectModificationNullKeyErrs(t *testing.T) {
	v := validation.NewObjectModificationValidator("NullableKey", func(old, new string) bool { return false },
		func(e read.Engine) read.Engine { return e }, func(read.Engine, int32) string { return "" })
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(v))
	mustCycle(t, p, add(NullableKey{nil, ptr("a")}))
	r := onlyResult(t, failedStatus(t, p, add(NullableKey{nil, ptr("b")})))
	if r.Type != producer.ValidationResultError || !errors.Is(r.Err, index.ErrNullKeyValue) {
		t.Fatalf("result %v %q, want an error for the null key", r.Type, r.Message)
	}
}
