// SPDX-License-Identifier: Apache-2.0

package validation

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/internal/javafmt"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

const recordCountPercentChangeName = "com.netflix.hollow.api.producer.validation.RecordCountPercentChangeValidator"

// RecordCountPercentChangeThreshold sets how much of a type a cycle may
// change, each as a fraction of the previous cycle's record count (0.01 is
// 1%), read at every validation (Java's RecordCountPercentChangeValidator.
// Threshold). A nil threshold is not checked. RemovedPercentageThreshold
// and UpdatedPercentageThreshold must be between 0 and 1,
// AddedPercentageThreshold at least 0. As in Java, a threshold that turns
// negative after construction is not checked, and a NaN threshold fails
// every validation that has a previous state to compare with.
type RecordCountPercentChangeThreshold struct {
	// RemovedPercentageThreshold returns the largest fraction of records
	// a cycle may remove, exclusive.
	RemovedPercentageThreshold func() float32
	// AddedPercentageThreshold returns the largest fraction of records a
	// cycle may add, exclusive.
	AddedPercentageThreshold func() float32
	// UpdatedPercentageThreshold returns the largest fraction of records a
	// cycle may update, exclusive.
	UpdatedPercentageThreshold func() float32
}

// RecordCountPercentChangeValidator fails a cycle when the records of a
// type it adds, removes or updates make up as large a fraction of the
// previous cycle's records as the threshold or more (Java's
// RecordCountPercentChangeValidator). A record is updated when the cycle
// removed a record and added one with the same primary key; it then counts
// as neither added nor removed. The type must be an object type with a
// primary key.
//
// It passes when the previous cycle had no records of the type, as on the
// first cycle of a delta chain.
type RecordCountPercentChangeValidator struct {
	typeName string
	removed  func() float32
	added    func() float32
	updated  func() float32
}

// NewRecordCountPercentChangeValidator returns a validator of typeName's
// changes. It fails, as Java's Threshold builder does, when a threshold's
// current value is out of range.
func NewRecordCountPercentChangeValidator(typeName string, threshold RecordCountPercentChangeThreshold) (*RecordCountPercentChangeValidator, error) {
	if f := threshold.RemovedPercentageThreshold; f != nil && (f() < 0 || f() > 1) {
		return nil, fmt.Errorf("removed percentage threshold must be between 0 and 1, value %s is invalid.", javafmt.String(f()))
	}
	if f := threshold.UpdatedPercentageThreshold; f != nil && (f() < 0 || f() > 1) {
		return nil, fmt.Errorf("updated percentage threshold must be between 0 and 1, value %s is invalid.", javafmt.String(f()))
	}
	if f := threshold.AddedPercentageThreshold; f != nil && f() < 0 {
		return nil, fmt.Errorf("added percentage threshold must be >= 0, value %s is invalid.", javafmt.String(f()))
	}
	unchecked := func() float32 { return -1 }
	v := &RecordCountPercentChangeValidator{typeName: typeName, removed: unchecked, added: unchecked, updated: unchecked}
	if threshold.RemovedPercentageThreshold != nil {
		v.removed = threshold.RemovedPercentageThreshold
	}
	if threshold.AddedPercentageThreshold != nil {
		v.added = threshold.AddedPercentageThreshold
	}
	if threshold.UpdatedPercentageThreshold != nil {
		v.updated = threshold.UpdatedPercentageThreshold
	}
	return v, nil
}

// Name returns Java's name of the validator for the type.
func (v *RecordCountPercentChangeValidator) Name() string {
	return recordCountPercentChangeName + "_" + v.typeName
}

// Validate compares the cycle's changes to the type with the thresholds.
func (v *RecordCountPercentChangeValidator) Validate(_ context.Context, state *producer.ReadState) producer.ValidationResult {
	t, ok := state.Engine.Type(v.typeName)
	if !ok {
		return thrown(v, errors.New("type not loaded or does not exist in dataset; type="+v.typeName))
	}
	// Java's data accessor, which counts the changes, takes only object
	// types with a primary key.
	if t.Schema.Kind != schema.ObjectKind {
		return thrown(v, fmt.Errorf("Unsupported DataType=%s with SchemaType=%s : Only supported type=OBJECT", v.typeName, javaSchemaType(t.Schema.Kind)))
	}
	if len(t.Schema.PrimaryKey) == 0 {
		return thrown(v, fmt.Errorf("Unsupported DataType=%s with SchemaType=OBJECT : PrimaryKey is missing", v.typeName))
	}
	previousOrdinals := state.PreviousOrdinals(v.typeName)
	previousCount := count(previousOrdinals)
	if previousCount == 0 {
		return producer.NewValidationResult(v.Name()).Passed("Ignore the check if previous records are empty.")
	}
	added, removed, updated, err := v.changes(state, t.Schema.PrimaryKey, previousOrdinals)
	if err != nil {
		return thrown(v, err)
	}

	addedPercent := float32(added) / float32(previousCount)
	removedPercent := float32(removed) / float32(previousCount)
	updatedPercent := float32(updated) / float32(previousCount)
	addedThreshold, removedThreshold, updatedThreshold := v.added(), v.removed(), v.updated()

	b := producer.NewValidationResult(v.Name()).
		Detail("addedRecordNumber", added).
		Detail("removedRecordNumber", removed).
		Detail("updatedRecordNumber", updated).
		Detail("previousRecordNumber", previousCount).
		Detail("addedPercentageThreshold", addedThreshold).
		Detail("removedPercentageThreshold", removedThreshold).
		Detail("updatedPercentageThreshold", updatedThreshold)

	// A negative threshold is not checked. The comparisons are Java's, so a
	// NaN threshold fails the validation, without naming a change in the
	// message, as in Java.
	within := func(percent, threshold float32) bool { return threshold < 0 || percent < threshold }
	addedOver := addedThreshold >= 0 && addedPercent >= addedThreshold
	removedOver := removedThreshold >= 0 && removedPercent >= removedThreshold
	updatedOver := updatedThreshold >= 0 && updatedPercent >= updatedThreshold
	pct := func(f float32) string { return javafmt.Fixed(f*100, 2) }
	if within(addedPercent, addedThreshold) && within(removedPercent, removedThreshold) && within(updatedPercent, updatedThreshold) {
		return b.Passed(fmt.Sprintf("%s added=%s%% (<%s%%), removed=%s%% (<%s%%), updated=%s%% (<%s%%)",
			v.Name(), pct(addedPercent), pct(addedThreshold), pct(removedPercent),
			pct(removedThreshold), pct(updatedPercent), pct(updatedThreshold)))
	}
	var details []string
	if addedOver {
		details = append(details, fmt.Sprintf("added %s%% > %s%%", pct(addedPercent), pct(addedThreshold)))
	}
	if removedOver {
		details = append(details, fmt.Sprintf("removed %s%% > %s%%", pct(removedPercent), pct(removedThreshold)))
	}
	if updatedOver {
		details = append(details, fmt.Sprintf("updated %s%% > %s%%", pct(updatedPercent), pct(updatedThreshold)))
	}
	return b.Failed(fmt.Sprintf("'%s' record count change exceeds threshold: %s", v.typeName, strings.Join(details, ", ")))
}

// changes counts the records the cycle added, removed and updated, as
// Java's AbstractHollowDataAccessor.computeDataChange does: each added
// record whose key a removed record had is an update of that record.
func (v *RecordCountPercentChangeValidator) changes(state *producer.ReadState, key []string, previousOrdinals []uint64) (added, removed, updated int, err error) {
	populated := state.PopulatedOrdinals(v.typeName)
	addedOrdinals := andNot(populated, previousOrdinals)
	removedOrdinals := andNot(previousOrdinals, populated)
	added, removed = count(addedOrdinals), count(removedOrdinals)
	if added == 0 {
		return added, removed, 0, nil
	}
	previous, _ := state.Previous()
	// The removed records' keys are read from the previous state, where
	// Java reads them from the records its engine keeps until the next
	// delta; the added records' from the new state.
	removedKeys, err := keysOf(*previous, v.typeName, key, removedOrdinals)
	if err != nil {
		return 0, 0, 0, err
	}
	addedKeys, err := keysOf(*state.Engine, v.typeName, key, addedOrdinals)
	if err != nil {
		return 0, 0, 0, err
	}
	matched := make([]uint64, len(removedOrdinals))
	for ordinal := range read.PopulatedOrdinals(addedOrdinals) {
		k, _ := addedKeys.RecordKey(ordinal)
		if err := removedKeys.CheckKey(k...); err != nil {
			// Java's getMatchingOrdinal throws for it.
			return 0, 0, 0, fmt.Errorf("cannot match the key %s of an added record with the removed records: %w", javafmt.Array(k), err)
		}
		if r, ok := removedKeys.Find(k...); ok {
			updated++
			added--
			if !isSet(matched, r) {
				matched[r>>6] |= 1 << (uint(r) & 63)
				removed--
			}
		}
	}
	return added, removed, updated, nil
}
