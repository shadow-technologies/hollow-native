// SPDX-License-Identifier: Apache-2.0

package validation

import (
	"context"
	"fmt"
	"strconv"

	"github.com/shadow-technologies/hollow-native/go/producer"
)

const (
	minRecordCountInvalidThresholdMsg = "Minimum record count validation for type %s has failed due to invalid threshold: %s"
	minRecordCountFailedMsg           = "Minimum record count validation for type %s has failed since the record count %d is less than the " +
		"configured threshold of %d"

	detailAllowableMinRecordCount = "AllowableMinRecordCount"
	detailRecordCount             = "RecordCount"

	// maxTypeRecords is the most records a Hollow type holds (1<<29).
	maxTypeRecords = 1 << 29
)

// MinimumRecordCountValidator fails a cycle when a type holds fewer records
// than a threshold (Java's MinimumRecordCountValidator), guarding against
// publishing a state that lost most of its data. The threshold is read at
// every validation; a missing, negative or larger than 1<<29 (the most
// records a type can hold) threshold fails the validation with an error.
type MinimumRecordCountValidator struct {
	typeName       string
	minRecordCount func() (count int, ok bool)
}

// NewMinimumRecordCountValidator returns a validator requiring typeName to
// hold at least minRecordCount records.
func NewMinimumRecordCountValidator(typeName string, minRecordCount int) *MinimumRecordCountValidator {
	return NewDynamicMinimumRecordCountValidator(typeName, func() (int, bool) { return minRecordCount, true })
}

// NewDynamicMinimumRecordCountValidator returns a validator whose threshold
// is read from minRecordCount at every validation (Java's
// Supplier<Integer>), so that a change takes effect at the next cycle. A
// validation at which it returns false (Java's supplier returning null)
// errs, as does one with a nil function.
func NewDynamicMinimumRecordCountValidator(typeName string, minRecordCount func() (count int, ok bool)) *MinimumRecordCountValidator {
	return &MinimumRecordCountValidator{typeName: typeName, minRecordCount: minRecordCount}
}

// Name returns Java's name of the validator for the type.
func (v *MinimumRecordCountValidator) Name() string {
	return "MinimumRecordCountValidator_" + v.typeName
}

// Validate compares the type's record count with the threshold.
func (v *MinimumRecordCountValidator) Validate(_ context.Context, state *producer.ReadState) producer.ValidationResult {
	b := producer.NewValidationResult(v.Name())
	minCount, ok := 0, false
	if v.minRecordCount != nil {
		minCount, ok = v.minRecordCount()
	}
	if !ok || minCount < 0 || minCount > maxTypeRecords {
		value := "null"
		if ok {
			value = strconv.Itoa(minCount)
		}
		return b.Error(fmt.Errorf(minRecordCountInvalidThresholdMsg, v.typeName, value))
	}
	b.Detail(detailTypeName, v.typeName).Detail(detailAllowableMinRecordCount, minCount)
	if _, ok := state.Engine.Type(v.typeName); !ok {
		return thrown(v, fmt.Errorf("MinimumRecordCountValidator: type %s not found in the state", v.typeName))
	}
	recordCount := count(state.PopulatedOrdinals(v.typeName))
	b.Detail(detailRecordCount, recordCount)
	if recordCount < minCount {
		return b.Failed(fmt.Sprintf(minRecordCountFailedMsg, v.typeName, recordCount, minCount))
	}
	return b.Passed(fmt.Sprintf("MinimumRecordCount type=%s, numRecords=%d, threshold=%d", v.typeName, recordCount, minCount))
}
