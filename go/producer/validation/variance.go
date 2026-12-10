// SPDX-License-Identifier: Apache-2.0

package validation

import (
	"context"
	"errors"
	"fmt"
	"math"

	"github.com/shadow-technologies/hollow-native/go/internal/javafmt"
	"github.com/shadow-technologies/hollow-native/go/producer"
)

const (
	recordCountVarianceName = "com.netflix.hollow.api.producer.validation.RecordCountVarianceValidator"

	zeroPreviousCountMsg = "Previous record count is 0. Not running RecordCountVarianceValidator for type %s. " +
		"This scenario is not expected except when starting a new namespace."
	failedRecordCountMsg = "Record count validation for type %s has failed as actual change percent %s " +
		"is greater than allowed change percent %s."
	nullThresholdMsg = "Record count validation for type %s has failed because the variance threshold was null."

	detailAllowableVariancePercent = "AllowableVariancePercent"
	detailLatestRecordCount        = "LatestRecordCount"
	detailPreviousRecordCount      = "PreviousRecordCount"
	detailActualChangePercent      = "ActualChangePercent"
	detailSkipped                  = "skipped"
)

// RecordCountVarianceValidator fails a cycle when the number of records of
// a type changes from the previous cycle by more than an allowed percentage
// of the previous count, in either direction (Java's
// RecordCountVarianceValidator). An allowance of 0 keeps the count fixed
// (the states of a country, say); 10 allows a tenth more or fewer records.
//
// It passes, reporting the detail "skipped", when the previous cycle had no
// records of the type, as on the first cycle of a delta chain.
type RecordCountVarianceValidator struct {
	typeName  string
	allowance func() (float32, bool)
}

// NewRecordCountVarianceValidator returns a validator allowing the count of
// typeName's records to vary by allowableVariancePercent percent. It fails
// for a negative allowance.
func NewRecordCountVarianceValidator(typeName string, allowableVariancePercent float32) (*RecordCountVarianceValidator, error) {
	return NewDynamicRecordCountVarianceValidator(typeName, func() (float32, bool) { return allowableVariancePercent, true })
}

// NewDynamicRecordCountVarianceValidator returns a validator whose allowance
// is read from allowableVariancePercent at every validation, so that a
// change takes effect at the next cycle. A validation at which it returns
// false (Java's supplier returning null) fails. Construction fails when
// the function is nil or its current allowance is missing or negative.
func NewDynamicRecordCountVarianceValidator(typeName string, allowableVariancePercent func() (percent float32, ok bool)) (*RecordCountVarianceValidator, error) {
	if allowableVariancePercent == nil {
		return nil, errors.New("RecordCountVarianceValidator for type " + typeName + ": nil allowableVariancePercent")
	}
	if p, ok := allowableVariancePercent(); !ok || p < 0 {
		value := "null"
		if ok {
			value = javafmt.String(p)
		}
		return nil, fmt.Errorf("RecordCountVarianceValidator for type %s: cannot have allowableVariancePercent be null or less than 0. Value provided: %s", typeName, value)
	}
	return &RecordCountVarianceValidator{typeName: typeName, allowance: allowableVariancePercent}, nil
}

// Name returns Java's name of the validator for the type.
func (v *RecordCountVarianceValidator) Name() string {
	return recordCountVarianceName + "_" + v.typeName
}

// Validate compares the type's record count with the previous cycle's.
func (v *RecordCountVarianceValidator) Validate(_ context.Context, state *producer.ReadState) producer.ValidationResult {
	b := producer.NewValidationResult(v.Name())
	allowed, ok := v.allowance()
	if !ok {
		return b.Failed(fmt.Sprintf(nullThresholdMsg, v.typeName))
	}
	b.Detail(detailAllowableVariancePercent, allowed).Detail(detailTypeName, v.typeName)

	latest := count(state.PopulatedOrdinals(v.typeName))
	previous := count(state.PreviousOrdinals(v.typeName))
	b.Detail(detailLatestRecordCount, latest).Detail(detailPreviousRecordCount, previous)
	if previous == 0 {
		return b.Detail(detailSkipped, true).Passed(fmt.Sprintf(zeroPreviousCountMsg, v.typeName))
	}

	actual := changePercent(latest, previous)
	b.Detail(detailActualChangePercent, actual)
	if javaFloatCompare(actual, allowed) > 0 {
		return b.Failed(fmt.Sprintf(failedRecordCountMsg, v.typeName, javafmt.String(actual), javafmt.String(allowed)))
	}
	return b.Passed(fmt.Sprintf("%s percentChange=%s%%, threshold=%s%%", v.Name(), javafmt.Fixed(actual, 2), javafmt.Fixed(allowed, 2)))
}

// changePercent is the change from previous to latest as a percentage of
// previous, computed in float32 as Java does.
func changePercent(latest, previous int) float32 {
	diff := latest - previous
	if diff < 0 {
		diff = -diff
	}
	return float32(100) * float32(diff) / float32(previous)
}

// javaFloatCompare is Java's Float.compare: NaN is greater than every
// other value and equal to itself, and -0.0 is less than 0.0.
func javaFloatCompare(a, b float32) int {
	switch {
	case a < b:
		return -1
	case a > b:
		return 1
	}
	ab, bb := javaFloatBits(a), javaFloatBits(b)
	switch {
	case ab == bb:
		return 0
	case ab < bb:
		return -1
	}
	return 1
}

// javaFloatBits is Java's Float.floatToIntBits: the bits of f, with every
// NaN collapsed to one.
func javaFloatBits(f float32) int32 {
	if f != f {
		return 0x7fc00000
	}
	return int32(math.Float32bits(f))
}
