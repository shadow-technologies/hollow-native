// SPDX-License-Identifier: Apache-2.0

package validation_test

import (
	"context"
	"fmt"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/producer/validation"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// The tests below are Java's DuplicateDataDetectionValidatorTests, case by
// case.

const (
	fullScanSummary = "distinct keys that each have duplicate records affecting"
	deltaCheck      = "delta check"
)

func incremental(t *testing.T) *validation.DuplicateDataDetectionValidator {
	t.Helper()
	return dddFor(t, validation.WithIncremental(func() bool { return true }))
}

func dddFor(t *testing.T, opts ...validation.DuplicateDataDetectionOption) *validation.DuplicateDataDetectionValidator {
	t.Helper()
	v, err := validation.NewDuplicateDataDetectionValidatorForStruct(TypeWithPrimaryKey{}, opts...)
	if err != nil {
		t.Fatal(err)
	}
	return v
}

func TestDDDFailMissingSchema(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(validation.NewDuplicateDataDetectionValidator("FakeType")))
	status := failedStatus(t, p, func(s *producer.WriteState) error {
		_, err := s.Engine().AddString("hello")
		return err
	})
	if len(status.Results) != 1 || !strings.HasSuffix(status.Results[0].Message, "(see initializeDataModel)") {
		t.Fatalf("results = %v", status.Results)
	}
	r := status.Results[0]
	if r.Type != producer.ValidationResultFailed || r.Name != "com.netflix.hollow.api.producer.validation.DuplicateDataDetectionValidator_FakeType" ||
		r.Details["Typename"] != "FakeType" {
		t.Fatalf("result = %v", r)
	}
}

func TestDDDErrorMessageIsTruncatedWhenThereAreManyDuplicates(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t)))
	var recs []TypeWithPrimaryKey
	for i := range 1000 {
		recs = append(recs, rec(1, fmt.Sprintf("Duplicate%d", i)))
	}
	msg := firstMessage(t, p, add(recs...))
	requireContains(t, msg, "1 distinct keys that each have duplicate records affecting 1000 records")
	want := "Duplicate keys found for type TypeWithPrimaryKey. Primarykey in schema is [id]. Duplicate IDs are: " +
		"[1] (count=1000) ... (1 distinct keys that each have duplicate records affecting 1000 records; showing at most 10 keys)"
	if msg != want {
		t.Fatalf("message\n%s\nwant\n%s", msg, want)
	}
}

func TestDDDReportsAtMostTenKeys(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(dddFor(t)))
	var recs []TypeWithPrimaryKey
	for i := range 30 {
		recs = append(recs, rec(int32(i), "a"), rec(int32(i), "b"))
	}
	msg := firstMessage(t, p, add(recs...))
	requireContains(t, msg, "(10 distinct keys that each have duplicate records affecting 20 records; showing at most 10 keys)")
}

func TestDDDDeltaDetectsNewVsExistingDuplicate(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t)))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C")))
	msg := firstMessage(t, p, add(rec(1, "A"), rec(2, "B"), rec(2, "B_dup"), rec(3, "C")))
	requireContains(t, msg, deltaCheck)
	requireContains(t, msg, "[2]")
	want := "Duplicate keys found for type TypeWithPrimaryKey (delta check - exact counts available on snapshot cycles). " +
		"Primarykey in schema is [id]. Duplicate keys: [2] ... (1 distinct duplicate keys detected; showing at most 10 keys)"
	if msg != want {
		t.Fatalf("message\n%s\nwant\n%s", msg, want)
	}
}

func TestDDDDeltaDetectsNewVsNewDuplicate(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t)))
	mustCycle(t, p, add(rec(1, "A")))
	msg := firstMessage(t, p, add(rec(1, "A"), rec(5, "E"), rec(5, "E_dup")))
	requireContains(t, msg, deltaCheck)
	requireContains(t, msg, "[5]")
}

func TestDDDDeltaWithNoNewOrdinalsPassesValidation(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t)))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
}

func TestDDDSnapshotDetectsPreExistingDuplicates(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t)))
	msg := firstMessage(t, p, add(rec(1, "A"), rec(1, "A_dup"), rec(2, "B")))
	requireContains(t, msg, fullScanSummary)
}

func TestDDDDeltaWithModifiedRecordPassesValidation(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t)))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B_modified")))
}

func TestDDDDeltaAfterFailedValidationPassesCorrectly(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t)))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	failedStatus(t, p, add(rec(1, "A"), rec(2, "B"), rec(2, "B_dup")))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C")))
}

func TestDDDRebuildsIndexAfterSkippingAPublishedVersion(t *testing.T) {
	skip := false
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t)),
		producer.WithSkipValidation(func() bool { return skip }))
	mustCycle(t, p, add(rec(1, "A")))
	skip = true
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	skip = false
	msg := firstMessage(t, p, add(rec(1, "A"), rec(2, "B"), rec(2, "B_dup")))
	requireContains(t, msg, fullScanSummary)
	requireContains(t, msg, "[2]")
}

func TestDDDRestoreToOlderVersionDropsLaggedIndex(t *testing.T) {
	pub := producer.NewInMemoryPublisher()
	p := newProducer(t, pub, producer.WithValidator(incremental(t)))
	if err := p.InitializeDataModelFromStructs(TypeWithPrimaryKey{}); err != nil {
		t.Fatal(err)
	}
	v1 := mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C")))
	if err := p.RestoreState(v1, snapshot(t, pub, v1)); err != nil {
		t.Fatal(err)
	}
	msg := firstMessage(t, p, add(rec(1, "A"), rec(2, "B"), rec(2, "B_dup")))
	requireContains(t, msg, fullScanSummary)
}

func TestDDDRestoreThenCleanCyclePassesAndResumesIncrementalNextCycle(t *testing.T) {
	pub := producer.NewInMemoryPublisher()
	p := newProducer(t, pub, producer.WithValidator(incremental(t)))
	if err := p.InitializeDataModelFromStructs(TypeWithPrimaryKey{}); err != nil {
		t.Fatal(err)
	}
	v1 := mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C")))
	if err := p.RestoreState(v1, snapshot(t, pub, v1)); err != nil {
		t.Fatal(err)
	}
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(4, "D")))
	msg := firstMessage(t, p, add(rec(1, "A"), rec(2, "B"), rec(4, "D"), rec(5, "E"), rec(5, "E_dup")))
	requireContains(t, msg, deltaCheck)
	requireContains(t, msg, "[5]")
}

func TestDDDDefaultConstructorRunsFullScanEveryCycle(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(dddFor(t)))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	msg := firstMessage(t, p, add(rec(1, "A"), rec(2, "B"), rec(2, "B_dup")))
	requireContains(t, msg, fullScanSummary)
	requireNotContains(t, msg, deltaCheck)
}

func TestDDDSupplierReturningFalseRunsFullScan(t *testing.T) {
	var enabled atomic.Bool
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(dddFor(t, validation.WithIncremental(enabled.Load))))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	msg := firstMessage(t, p, add(rec(1, "A"), rec(2, "B"), rec(2, "B_dup")))
	requireContains(t, msg, fullScanSummary)
	requireNotContains(t, msg, deltaCheck)
}

func TestDDDSupplierFlipResumesIncrementalOnNextCycle(t *testing.T) {
	var enabled atomic.Bool
	enabled.Store(true)
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(dddFor(t, validation.WithIncremental(enabled.Load))))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	enabled.Store(false)
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C")))
	enabled.Store(true)
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C"), rec(4, "D")))
	msg := firstMessage(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C"), rec(4, "D"), rec(5, "E"), rec(5, "E_dup")))
	requireContains(t, msg, deltaCheck)
	requireContains(t, msg, "[5]")
}

func TestDDDDeltaWithOrdinalReuseDoesNotProduceFalsePositive(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t)))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	mustCycle(t, p, add(rec(1, "A_v2"), rec(2, "B")))
	mustCycle(t, p, add(rec(1, "A_v3"), rec(2, "B"), rec(3, "C")))
}

func TestDDDDeltaWithOrdinalReuseStillDetectsRealDuplicate(t *testing.T) {
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t)))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	mustCycle(t, p, add(rec(1, "A_v2"), rec(2, "B")))
	msg := firstMessage(t, p, add(rec(1, "A_v3"), rec(2, "B"), rec(2, "B_dup")))
	requireContains(t, msg, deltaCheck)
	requireContains(t, msg, "[2]")
}

func TestDDDDeltaIndexNotAdvancedWhenAnotherValidatorFailsTheCycle(t *testing.T) {
	other := &toggleValidator{}
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(incremental(t), other))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C")))
	other.fail.Store(true)
	status := failedStatus(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C"), rec(4, "D")))
	if !status.Results[0].Passed() || status.Results[1].Passed() {
		t.Fatalf("results = %v", status.Results)
	}
	other.fail.Store(false)
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C"), rec(4, "D")))
}

func TestDDDBaselineDroppedWhenAnotherValidatorFailsTheCycle(t *testing.T) {
	var enabled atomic.Bool
	enabled.Store(true)
	other := &toggleValidator{}
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(dddFor(t, validation.WithIncremental(enabled.Load)), other))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	enabled.Store(false)
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C")))
	enabled.Store(true)
	other.fail.Store(true)
	failedStatus(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C"), rec(4, "D")))
	other.fail.Store(false)
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B"), rec(3, "C"), rec(4, "D")))
}

func TestDDDProducerReinitRebuildsBaselineViaEngineChange(t *testing.T) {
	v := incremental(t)
	p1 := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(v))
	mustCycle(t, p1, add(rec(1, "A"), rec(2, "B")))
	mustCycle(t, p1, add(rec(1, "A"), rec(2, "B"), rec(3, "C")))

	p2 := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(v))
	msg := firstMessage(t, p2, add(rec(1, "A"), rec(1, "A_dup")))
	requireContains(t, msg, fullScanSummary)
}

// The cases below go beyond Java's tests.

// A retained index that follows many cycles keeps finding exactly the
// duplicates a full scan finds.
func TestDDDIncrementalAgreesWithFullScanOverManyCycles(t *testing.T) {
	inc, full := incremental(t), dddFor(t)
	pi := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(inc))
	pf := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(full))
	names := map[int32]string{}
	for cycle := range 40 {
		var recs []TypeWithPrimaryKey
		for id := int32(0); id < 200; id++ {
			if (int(id)+cycle)%7 == 0 {
				continue // removed this cycle
			}
			if (int(id)*31+cycle)%11 == 0 {
				names[id] = fmt.Sprintf("v%d", cycle) // modified
			}
			recs = append(recs, rec(id, names[id]))
		}
		dup := cycle%5 == 4
		if dup {
			// An id present this cycle: (id+cycle)%7 == 1.
			id := ((1-cycle)%7+7)%7 + 7*(cycle%20)
			recs = append(recs, rec(int32(id), "dup"))
		}
		_, errI := pi.RunCycle(context.Background(), add(recs...))
		_, errF := pf.RunCycle(context.Background(), add(recs...))
		if (errI != nil) != dup || (errF != nil) != dup {
			t.Fatalf("cycle %d (duplicate %v): incremental error %v, full scan error %v", cycle, dup, errI, errF)
		}
		if dup {
			// The retained index followed every cycle: the check is a delta check.
			requireContains(t, errI.Error(), deltaCheck)
			requireNotContains(t, errF.Error(), deltaCheck)
		}
	}
}

func TestDDDWithFieldPathsAndEquality(t *testing.T) {
	byName := validation.NewDuplicateDataDetectionValidator("TypeWithPrimaryKey", validation.WithFieldPaths("name"))
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(byName))
	status := failedStatus(t, p, add(rec(1, "A"), rec(2, "A")))
	if got := status.Results[0].Details["FieldPaths"]; got != "[name]" {
		t.Fatalf("FieldPaths detail %q", got)
	}
	requireContains(t, status.Results[0].Message, "Duplicate IDs are: [A] (count=2)")

	// A producer keeps one validator per type and key, as Java's equals.
	a := validation.NewDuplicateDataDetectionValidator("T")
	if !a.Equal(validation.NewDuplicateDataDetectionValidator("T")) || a.Equal(validation.NewDuplicateDataDetectionValidator("T", validation.WithFieldPaths("id"))) ||
		a.Equal(validation.NewDuplicateDataDetectionValidator("U")) {
		t.Fatal("Equal does not compare type and field paths")
	}
}

func TestDDDForStructRequiresPrimaryKey(t *testing.T) {
	type NoKey struct{ ID int32 }
	if _, err := validation.NewDuplicateDataDetectionValidatorForStruct(NoKey{}); err == nil {
		t.Fatal("no error for a struct without a primary key")
	}
}

func TestDDDNotAnObjectAndNoPrimaryKey(t *testing.T) {
	list := must(schema.List("ListOfString", "String"))
	str := must(schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}}))
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(
		validation.NewDuplicateDataDetectionValidator("ListOfString"), validation.NewDuplicateDataDetectionValidator("String")))
	if err := p.InitializeDataModel(str, list); err != nil {
		t.Fatal(err)
	}
	status := failedStatus(t, p, func(s *producer.WriteState) error {
		ref, err := s.Engine().AddString("x")
		if err != nil {
			return err
		}
		_, err = s.Engine().AddList("ListOfString", []write.Ref{write.Ref(ref)})
		return err
	})
	requireContains(t, status.Results[0].Message, "is not Object. This validation cannot be done.")
	requireContains(t, status.Results[1].Message, "unable to find primary key for data type String")
}

func TestAddValidatorsForSchemaWithPrimaryKey(t *testing.T) {
	explicit := validation.NewDuplicateDataDetectionValidator("TypeWithPrimaryKey")
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(explicit))
	if err := p.InitializeDataModelFromStructs(TypeWithPrimaryKey{}); err != nil {
		t.Fatal(err)
	}
	if err := validation.AddValidatorsForSchemaWithPrimaryKey(p); err != nil {
		t.Fatal(err)
	}
	status := failedStatus(t, p, add(rec(1, "A"), rec(1, "B")))
	if len(status.Results) != 1 {
		t.Fatalf("%d results, want 1 (the validator already added is kept, no second one)", len(status.Results))
	}
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}

func TestDDDConsultsSupplierOncePerValidatedCycle(t *testing.T) {
	calls := 0
	v := dddFor(t, validation.WithIncremental(func() bool {
		calls++
		return true
	}))
	p := newProducer(t, producer.NewInMemoryPublisher(), producer.WithValidator(v))
	mustCycle(t, p, add(rec(1, "A")))
	mustCycle(t, p, add(rec(1, "A"), rec(2, "B")))
	if calls != 2 {
		t.Fatalf("incremental supplier called %d times over two cycles", calls)
	}
}
