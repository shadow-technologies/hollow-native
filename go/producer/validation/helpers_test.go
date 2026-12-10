// SPDX-License-Identifier: Apache-2.0

package validation_test

import (
	"bytes"
	"context"
	"errors"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// TypeWithPrimaryKey is the record of Java's DuplicateDataDetectionValidatorTests.
type TypeWithPrimaryKey struct {
	ID   int32  `hollow:"id,key"`
	Name string `hollow:"name,inline"`
}

func rec(id int32, name string) TypeWithPrimaryKey { return TypeWithPrimaryKey{ID: id, Name: name} }

// newProducer returns a producer staging and publishing in memory, with
// versions 1, 2, 3, ...
func newProducer(t *testing.T, pub *producer.InMemoryPublisher, opts ...producer.Option) *producer.Producer {
	t.Helper()
	var v atomic.Int64
	opts = append([]producer.Option{
		producer.WithBlobStager(producer.NewInMemoryBlobStager()),
		producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { return v.Add(1) })),
	}, opts...)
	p, err := producer.New(pub, opts...)
	if err != nil {
		t.Fatalf("producer.New: %v", err)
	}
	return p
}

// add returns a populate callback adding the records.
func add[T any](records ...T) func(*producer.WriteState) error {
	return func(s *producer.WriteState) error {
		for _, r := range records {
			if _, err := s.Add(r); err != nil {
				return err
			}
		}
		return nil
	}
}

func mustCycle(t *testing.T, p *producer.Producer, populate func(*producer.WriteState) error) int64 {
	t.Helper()
	v, err := p.RunCycle(context.Background(), populate)
	if err != nil {
		t.Fatalf("RunCycle: %v", err)
	}
	return v
}

// failedStatus runs a cycle that must fail validation and returns the
// validation status.
func failedStatus(t *testing.T, p *producer.Producer, populate func(*producer.WriteState) error) producer.ValidationStatus {
	t.Helper()
	_, err := p.RunCycle(context.Background(), populate)
	var verr *producer.ValidationStatusError
	if !errors.As(err, &verr) {
		t.Fatalf("RunCycle error = %v, want a ValidationStatusError", err)
	}
	return verr.Status
}

// firstMessage runs a cycle that must fail validation and returns the
// first result's message.
func firstMessage(t *testing.T, p *producer.Producer, populate func(*producer.WriteState) error) string {
	t.Helper()
	return failedStatus(t, p, populate).Results[0].Message
}

func requireContains(t *testing.T, s, sub string) {
	t.Helper()
	if !strings.Contains(s, sub) {
		t.Fatalf("%q does not contain %q", s, sub)
	}
}

func requireNotContains(t *testing.T, s, sub string) {
	t.Helper()
	if strings.Contains(s, sub) {
		t.Fatalf("%q contains %q", s, sub)
	}
}

func snapshot(t *testing.T, pub *producer.InMemoryPublisher, version int64) *read.Engine {
	t.Helper()
	data, ok := pub.Snapshot(version)
	if !ok {
		t.Fatalf("no snapshot of version %d", version)
	}
	e, err := read.ReadSnapshot(bytes.NewReader(data))
	if err != nil {
		t.Fatalf("read snapshot: %v", err)
	}
	return &e
}

// toggleValidator fails while fail is set.
type toggleValidator struct{ fail atomic.Bool }

func (v *toggleValidator) Name() string { return "ToggleValidator" }

func (v *toggleValidator) Validate(context.Context, *producer.ReadState) producer.ValidationResult {
	if v.fail.Load() {
		return producer.NewValidationResult(v.Name()).Failed("forced failure")
	}
	return producer.NewValidationResult(v.Name()).Passed()
}
