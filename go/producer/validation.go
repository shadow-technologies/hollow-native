// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"context"
	"errors"
	"fmt"
	"maps"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/shadow-technologies/hollow-native/go/internal/javafmt"
)

// Validator validates a produced state before it is announced (Java's
// ValidatorListener). Validators are listeners: they are added with
// WithValidator, WithListener or AddListener, run in the order they were
// added, and a validator may implement other listener interfaces (a
// CycleListener, for example) to receive their events too.
//
// The cycle fails, and the producer returns to its previous state, unless
// every validator passes. A validator that panics is reported as a result
// of type ValidationResultError holding the panic, as Java reports a
// validator that throws.
type Validator interface {
	// Name names the validator; its results carry the name.
	Name() string
	// Validate validates state, the cycle's new state, and returns the
	// result, which is usually built with NewValidationResult(v.Name()).
	Validate(ctx context.Context, state *ReadState) ValidationResult
}

// NamedValidator returns a validator, named name, of a function: the
// validator passes when fn returns nil and fails, with the error's text as
// the message and the error as Err, when it returns an error (Java's
// legacy HollowProducer.Validator throwing a ValidationException).
func NamedValidator(name string, fn func(ctx context.Context, state *ReadState) error) Validator {
	return &namedValidator{name, fn}
}

type namedValidator struct {
	name string
	fn   func(context.Context, *ReadState) error
}

func (v *namedValidator) Name() string { return v.name }

func (v *namedValidator) Validate(ctx context.Context, state *ReadState) ValidationResult {
	if err := v.fn(ctx, state); err != nil {
		r := NewValidationResult(v.name).Failed(err.Error())
		r.Err = err
		return r
	}
	return NewValidationResult(v.name).Passed()
}

// ValidationResultType is the type of a validation result (Java's
// ValidationResultType).
type ValidationResultType int

const (
	// ValidationResultPassed is a validation that passed.
	ValidationResultPassed ValidationResultType = iota
	// ValidationResultFailed is a validation that failed.
	ValidationResultFailed
	// ValidationResultError is a validator that failed with an unexpected
	// error and could not perform the validation.
	ValidationResultError
)

// String returns Java's name of the type: PASSED, FAILED or ERROR.
func (t ValidationResultType) String() string {
	switch t {
	case ValidationResultPassed:
		return "PASSED"
	case ValidationResultFailed:
		return "FAILED"
	case ValidationResultError:
		return "ERROR"
	}
	return "ValidationResultType(" + strconv.Itoa(int(t)) + ")"
}

// ValidationResult is the result of one validator (Java's
// ValidationResult). Build one with NewValidationResult.
type ValidationResult struct {
	// Type says whether the validation passed, failed, or could not be
	// performed.
	Type ValidationResultType
	// Name is the validator's name.
	Name string
	// Message describes the result; it may be empty for a pass.
	Message string
	// Details are named values describing the validation; nil when there
	// are none. They must not be modified.
	Details map[string]string
	// Err is the error of a result of type ValidationResultError (Java's
	// throwable); a failed result may carry one too.
	Err error
}

// Passed reports whether the validation passed.
func (r ValidationResult) Passed() bool { return r.Type == ValidationResultPassed }

// String renders the result as Java's ValidationResult.toString does, with
// the details in name order.
func (r ValidationResult) String() string {
	var sb strings.Builder
	fmt.Fprintf(&sb, "ValidationResult[name=%q result=%s ", r.Name, r.Type)
	if r.Message == "" && r.Type != ValidationResultFailed {
		sb.WriteString("message=null ")
	} else {
		fmt.Fprintf(&sb, "message=%q ", r.Message)
	}
	sb.WriteString("details={")
	for i, k := range slices.Sorted(maps.Keys(r.Details)) {
		if i > 0 {
			sb.WriteString(", ")
		}
		sb.WriteString(k + "=" + r.Details[k])
	}
	sb.WriteString("} throwable=")
	if r.Err == nil {
		sb.WriteString("null")
	} else {
		sb.WriteString(r.Err.Error())
	}
	sb.WriteString(" ]")
	return sb.String()
}

// ValidationResultBuilder builds a ValidationResult (Java's
// ValidationResult.ValidationResultBuilder). Building a result resets the
// details, so the builder may be reused.
type ValidationResultBuilder struct {
	name    string
	details map[string]string
}

// NewValidationResult starts building the result of the validator named
// name (Java's ValidationResult.from).
func NewValidationResult(name string) *ValidationResultBuilder {
	return &ValidationResultBuilder{name: name}
}

// Detail sets a detail. The value is converted to a string as Java's
// String.valueOf would: integers in decimal, floats as Java's
// Float.toString and Double.toString, nil as "null".
func (b *ValidationResultBuilder) Detail(name string, value any) *ValidationResultBuilder {
	if b.details == nil {
		b.details = make(map[string]string)
	}
	b.details[name] = javafmt.String(value)
	return b
}

// Passed builds a result that passed, with an optional message.
func (b *ValidationResultBuilder) Passed(message ...string) ValidationResult {
	return b.build(ValidationResultPassed, strings.Join(message, ""), nil)
}

// Failed builds a result that failed with a message.
func (b *ValidationResultBuilder) Failed(message string) ValidationResult {
	return b.build(ValidationResultFailed, message, nil)
}

// Error builds the result of a validator that could not perform the
// validation because of err (Java's builder.error(Throwable)). Its message
// is the error's text.
func (b *ValidationResultBuilder) Error(err error) ValidationResult {
	if err == nil {
		err = errors.New("validator error")
	}
	return b.build(ValidationResultError, err.Error(), err)
}

func (b *ValidationResultBuilder) build(t ValidationResultType, message string, err error) ValidationResult {
	r := ValidationResult{Type: t, Name: b.name, Message: message, Details: b.details, Err: err}
	b.details = nil
	return r
}

// ValidationStatus is the outcome of a cycle's validation stage: every
// validator's result, in the order the validators were added (Java's
// ValidationStatus).
type ValidationStatus struct {
	Version int64              // the version validated
	Results []ValidationResult // one per validator, in order
	Elapsed time.Duration      // how long validation took
}

// Passed reports whether every validator passed.
func (s ValidationStatus) Passed() bool {
	for _, r := range s.Results {
		if !r.Passed() {
			return false
		}
	}
	return true
}

// ValidationStatusError is the error of a cycle that failed validation
// (Java's ValidationStatusException). It unwraps to the errors the failed
// results carry.
type ValidationStatusError struct {
	Status ValidationStatus // the results of every validator
}

// Error lists the results that did not pass.
func (e *ValidationStatusError) Error() string {
	var failed []string
	for _, r := range e.Status.Results {
		if !r.Passed() {
			failed = append(failed, fmt.Sprintf("%s %s: %s", r.Name, r.Type, r.Message))
		}
	}
	return fmt.Sprintf("version %d: one or more validations failed: %s", e.Status.Version, strings.Join(failed, "; "))
}

// Unwrap returns the errors of the results that did not pass.
func (e *ValidationStatusError) Unwrap() []error {
	var errs []error
	for _, r := range e.Status.Results {
		if !r.Passed() && r.Err != nil {
			errs = append(errs, r.Err)
		}
	}
	return errs
}

// runValidator runs one validator, turning a panic into an error result.
func runValidator(ctx context.Context, v Validator, state *ReadState) (r ValidationResult) {
	defer func() {
		if x := recover(); x != nil {
			err, ok := x.(error)
			if !ok {
				err = fmt.Errorf("%v", x)
			}
			r = NewValidationResult(v.Name()).Error(fmt.Errorf("validator %s panicked: %w", v.Name(), err))
		}
	}()
	return v.Validate(ctx, state)
}
