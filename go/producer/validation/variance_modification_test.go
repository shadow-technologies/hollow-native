// SPDX-License-Identifier: Apache-2.0

package validation_test

import (
	"context"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/producer/validation"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// Java's RecordCountVarianceValidatorTests: the key is (id, name).
type VarianceRecord struct {
	ID   int32  `hollow:"id,key"`
	Name string `hollow:"name,key,inline"`
	Desc string `hollow:"desc,inline"`
}

func vr(id int32, name, desc string) VarianceRecord { return VarianceRecord{id, name, desc} }

func variance(t *testing.T, percent float32) *validation.RecordCountVarianceValidator {
	t.Helper()
	v, err := validation.NewRecordCountVarianceValidator("VarianceRecord", percent)
	if err != nil {
		t.Fatal(err)
	}
	return v
}

func TestRecordCountVarianceFailTooManyAdded(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(variance(t, 1)))
	mustCycle(t, p, add(vr(1, "Brad Pitt", "klsdjfla;sdjkf"), vr(1, "Angelina Jolie", "as;dlkfjasd;l")))
	status := failedStatus(t, p, add(vr(1, "Brad Pitt", "klsdjfla;sdjkf"), vr(2, "Angelina Jolie", "as;dlkfjasd;l"),
		vr(3, "Angelina Jolie1", "as;dlkfjasd;l"), vr(4, "Angelina Jolie2", "as;dlkfjasd;l"), vr(5, "Angelina Jolie3", "as;dlkfjasd;l"),
		vr(6, "Angelina Jolie4", "as;dlkfjasd;l"), vr(7, "Angelina Jolie5", "as;dlkfjasd;l")))
	if len(status.Results) != 1 || !strings.HasPrefix(status.Results[0].Message, "Record count validation for type") {
		t.Fatalf("results = %v", status.Results)
	}
	r := status.Results[0]
	if want := "Record count validation for type VarianceRecord has failed as actual change percent 250.0 is greater than allowed change percent 1.0."; r.Message != want {
		t.Fatalf("message %q, want %q", r.Message, want)
	}
	want := map[string]string{"AllowableVariancePercent": "1.0", "Typename": "VarianceRecord", "LatestRecordCount": "7",
		"PreviousRecordCount": "2", "ActualChangePercent": "250.0"}
	if len(r.Details) != len(want) {
		t.Fatalf("details %v, want %v", r.Details, want)
	}
	for k, v := range want {
		if r.Details[k] != v {
			t.Fatalf("details %v, want %v", r.Details, want)
		}
	}
	if r.Name != "com.netflix.hollow.api.producer.validation.RecordCountVarianceValidator_VarianceRecord" {
		t.Fatalf("name %q", r.Name)
	}
}

func TestRecordCountVarianceFailTooManyRemoved(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(variance(t, 1)))
	mustCycle(t, p, add(vr(1, "Brad Pitt", "klsdjfla;sdjkf"), vr(1, "Angelina Jolie", "as;dlkfjasd;l")))
	status := failedStatus(t, p, add(vr(1, "Brad Pitt", "klsdjfla;sdjkf"), vr(1, "Angelina Jolie", "as;dlkfjasd;l"),
		vr(1, "Bruce Willis", "as;dlkfjasd;l")))
	if len(status.Results) != 1 || !strings.HasPrefix(status.Results[0].Message, "Record count validation for type") {
		t.Fatalf("results = %v", status.Results)
	}
}

func TestRecordCountVariancePassNoMoreChangeThanExpected(t *testing.T) {
	pub := producer.NewInMemoryPublisher()
	v := variance(t, 50)
	var results []producer.ValidationResult
	p := newProducer(t, pub, producer.WithValidator(v), producer.WithListener(statusRecorder(&results)))
	mustCycle(t, p, add(vr(1, "Brad Pitt", "klsdjfla;sdjkf"), vr(1, "Angelina Jolie", "as;dlkfjasd;l")))
	version := mustCycle(t, p, add(vr(1, "Brad Pitt", "klsdjfla;sdjkf"), vr(2, "Angelina Jolie", "as;dlkfjasd;l"),
		vr(7, "Bruce Willis", "as;dlkfjasd;l")))
	typ, _ := snapshot(t, pub, version).Type("VarianceRecord")
	if n := typ.Object.PopulatedCount(); n != 3 {
		t.Fatalf("%d records, want 3", n)
	}
	// The first cycle has no previous records: skipped.
	first, second := results[0], results[1]
	if !first.Passed() || first.Details["skipped"] != "true" || !strings.HasPrefix(first.Message, "Previous record count is 0.") {
		t.Fatalf("first result %v", first)
	}
	want := "com.netflix.hollow.api.producer.validation.RecordCountVarianceValidator_VarianceRecord percentChange=50.00%, threshold=50.00%"
	if !second.Passed() || second.Message != want || second.Details["ActualChangePercent"] != "50.0" {
		t.Fatalf("second result %v", second)
	}
}

func TestRecordCountVarianceThresholds(t *testing.T) {
	if _, err := validation.NewRecordCountVarianceValidator("T", -1); err == nil {
		t.Fatal("negative allowance accepted")
	}
	if _, err := validation.NewDynamicRecordCountVarianceValidator("T", func() (float32, bool) { return 0, false }); err == nil {
		t.Fatal("missing allowance accepted")
	}
	if _, err := validation.NewDynamicRecordCountVarianceValidator("T", nil); err == nil {
		t.Fatal("nil allowance accepted")
	}
	// An allowance that goes missing later fails the validation; a change
	// takes effect at the next cycle.
	present, allowed := true, float32(10)
	v, err := validation.NewDynamicRecordCountVarianceValidator("VarianceRecord", func() (float32, bool) { return allowed, present })
	if err != nil {
		t.Fatal(err)
	}
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(v))
	mustCycle(t, p, add(vr(1, "a", ""), vr(2, "b", "")))
	present = false
	msg := firstMessage(t, p, add(vr(1, "a", ""), vr(2, "b", ""), vr(3, "c", "")))
	if want := "Record count validation for type VarianceRecord has failed because the variance threshold was null."; msg != want {
		t.Fatalf("message %q", msg)
	}
	present, allowed = true, 50
	mustCycle(t, p, add(vr(1, "a", ""), vr(2, "b", ""), vr(3, "c", "")))
}

// statusRecorder records the results of every validation.
func statusRecorder(results *[]producer.ValidationResult) producer.ValidationStatusListener {
	return &recorder{results: results}
}

type recorder struct{ results *[]producer.ValidationResult }

func (r *recorder) OnValidationStatusStart(int64) {}
func (r *recorder) OnValidationStatusComplete(s producer.ValidationStatus) {
	*r.results = append(*r.results, s.Results...)
}

// Java's ObjectModificationValidatorTest: the key is (id, code).
type TypeA struct {
	ID   int32  `hollow:"id,key"`
	Code string `hollow:"code,key,inline"`
	Data string `hollow:"data,inline"`
}

// dataOf reads a TypeA's data field, the way Java's test reads it through a
// GenericHollowObject.
func dataOf(e read.Engine, ordinal int32) string {
	t, _ := e.Type("TypeA")
	s, _ := t.Object.ReadString(ordinal, "data")
	return s
}

func modification(filter func(old, new string) bool) *validation.ObjectModificationValidator[read.Engine, string] {
	return validation.NewObjectModificationValidator("TypeA", filter,
		func(e read.Engine) read.Engine { return e }, dataOf)
}

type pair struct{ old, new string }

func recordingFilter(calls *[]pair) func(old, new string) bool {
	return func(old, new string) bool { *calls = append(*calls, pair{old, new}); return true }
}

func TestObjectModificationOnlyAdditions(t *testing.T) {
	var calls []pair
	var results []producer.ValidationResult
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(modification(recordingFilter(&calls))),
		producer.WithListener(statusRecorder(&results)))
	mustCycle(t, p, add(TypeA{1, "fo", "bar"}))
	mustCycle(t, p, add(TypeA{1, "fo", "bar"}, TypeA{2, "fo", "baz"}))
	if len(calls) != 0 {
		t.Fatalf("filter called %v", calls)
	}
	if results[0].Message != "Nothing to do because previous cycle has no TypeA" ||
		results[1].Message != "Nothing to do because TypeA has no removals or modifications" || results[1].Details["skipped"] != "true" {
		t.Fatalf("results %v", results)
	}
}

func TestObjectModificationOnlyRemovals(t *testing.T) {
	var calls []pair
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(modification(recordingFilter(&calls))))
	mustCycle(t, p, add(TypeA{1, "fo", "bar"}, TypeA{2, "fo", "baz"}))
	mustCycle(t, p, add(TypeA{1, "fo", "bar"}))
	if len(calls) != 0 {
		t.Fatalf("filter called %v", calls)
	}
}

func TestObjectModificationOnlyModifications(t *testing.T) {
	var calls []pair
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(modification(recordingFilter(&calls))))
	mustCycle(t, p, add(TypeA{1, "fo", "bar"}, TypeA{2, "fo", "baz"}))
	mustCycle(t, p, add(TypeA{1, "fo", "baz"}, TypeA{2, "fo", "baz"}))
	if len(calls) != 1 || calls[0] != (pair{"bar", "baz"}) {
		t.Fatalf("filter calls %v, want one with bar, baz", calls)
	}
}

func TestObjectModificationValidationFailure(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(
		modification(func(old, new string) bool { return len(old) <= len(new) })))
	mustCycle(t, p, add(TypeA{1, "fo", "bar"}))
	status := failedStatus(t, p, add(TypeA{1, "fo", "ba"}))
	r := status.Results[0]
	if r.Message != "Validation failed for candidate key" || r.Details["candidateKey"] != "[1, fo]" ||
		r.Details["fromOrdinal"] != "0" || r.Details["toOrdinal"] != "1" || r.Details["Typename"] != "TypeA" ||
		r.Name != "ObjectModificationValidator_TypeA" {
		t.Fatalf("result %v", r)
	}
	// The failed cycle rolled back; the same modification fails again.
	failedStatus(t, p, add(TypeA{1, "fo", "ba"}))
	mustCycle(t, p, add(TypeA{1, "fo", "barn"}))
}

func TestObjectModificationMissingTypeAndNotAnObject(t *testing.T) {
	v := validation.NewObjectModificationValidator("Missing", func(a, b string) bool { return true },
		func(e read.Engine) read.Engine { return e }, dataOf)
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(v))
	msg := firstMessage(t, p, add(TypeA{1, "fo", "bar"}))
	if msg != "Cannot execute ObjectModificationValidator on missing type Missing" {
		t.Fatalf("message %q", msg)
	}
}

func TestValidatorPanicIsAnErrorResult(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(
		producer.NamedValidator("boom", func(context.Context, *producer.ReadState) error { panic("boom") })))
	status := failedStatus(t, p, add(TypeA{1, "fo", "bar"}))
	if r := status.Results[0]; r.Type != producer.ValidationResultError || r.Err == nil || !strings.Contains(r.Message, "boom") {
		t.Fatalf("result %v", r)
	}
}
