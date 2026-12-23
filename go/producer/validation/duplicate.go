// SPDX-License-Identifier: Apache-2.0

package validation

import (
	"context"
	"fmt"
	"log/slog"
	"slices"
	"strings"
	"sync"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/internal/javafmt"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// MaxDisplayedDuplicateKeys is the most duplicate keys a
// DuplicateDataDetectionValidator looks for and reports.
const MaxDisplayedDuplicateKeys = 10

const (
	duplicateDataDetectionName = "com.netflix.hollow.api.producer.validation.DuplicateDataDetectionValidator"

	duplicateKeysFoundMsg = "Duplicate keys found for type %s. Primarykey in schema is %s. " +
		"Duplicate IDs are: %s"
	duplicateKeysFoundDeltaMsg = "Duplicate keys found for type %s (delta check - exact counts available on snapshot cycles). " +
		"Primarykey in schema is %s. Duplicate keys: %s"
	noPrimaryKeyMsg = "DuplicateDataDetectionValidator defined but unable to find primary key " +
		"for data type %s. Please check schema definition."
	noSchemaFoundMsg = "DuplicateDataDetectionValidator defined for data type %s but schema not found." +
		"Please check that the HollowProducer is initialized with the data type's schema " +
		"(see initializeDataModel)"
	notAnObjectMsg = "DuplicateDataDetectionValidator is defined but schema type of %s " +
		"is not Object. This validation cannot be done."

	detailFieldPaths = "FieldPaths"
	detailTypeName   = "Typename"
)

// DuplicateDataDetectionValidator fails a cycle when two or more records of
// a type have the same primary key (Java's DuplicateDataDetectionValidator).
//
// The key is the primary key the type's schema declares, or the field paths
// given with WithFieldPaths. If every field of a type is part of its key,
// duplicates are folded into one record as they are added, and the
// validator never fails.
//
// By default every cycle indexes the type's records and looks for
// duplicate keys ("full scan"). With WithIncremental, the validator keeps an
// index of the last announced state between cycles and checks only the
// records a cycle adds, against each other and against that index, which
// costs time proportional to the change rather than to the type: the
// first cycle, and the first cycle after a restore, a full-scan cycle or a
// change of the producer's read state, builds the index ("baseline").
// A cycle that fails, for any reason, leaves the index at the last
// announced state.
//
// The validator must be added to the producer as a listener, which
// WithValidator does, so that it learns the outcome of each cycle and of
// restores. A validator should not be shared by producers running cycles
// concurrently.
type DuplicateDataDetectionValidator struct {
	typeName    string
	fieldPaths  []string // nil: the schema's primary key
	incremental func() bool

	mu sync.Mutex
	// lagged indexes the last announced state, in incremental mode.
	lagged *index.UniqueKey
	// laggedEngine is the most recent state indexed by lagged. It must be
	// the previous state of the next incremental check.
	laggedEngine *read.Engine
	feed         stateFeed
	action       cycleAction
}

// cycleAction is what the validation of a cycle did with the lagged index,
// for OnCycleComplete to advance or drop it.
type cycleAction int

const (
	actionNone cycleAction = iota
	actionBuiltBaseline
	actionRanDelta
)

// DuplicateDataDetectionOption configures a DuplicateDataDetectionValidator.
type DuplicateDataDetectionOption func(*DuplicateDataDetectionValidator)

// WithFieldPaths sets the key's field paths, in place of the primary key
// the type's schema declares.
func WithFieldPaths(fieldPaths ...string) DuplicateDataDetectionOption {
	return func(v *DuplicateDataDetectionValidator) { v.fieldPaths = slices.Clone(fieldPaths) }
}

// WithIncremental turns on the incremental (delta-aware) mode while
// enabled returns true. It is consulted once per cycle, so that a dynamic
// setting takes effect at the next cycle; a cycle in which it returns false
// runs a full scan and drops the retained index. The retained index also
// follows each announced state incrementally while enabled returns true.
// The keys an incremental check reports are those added twice in the
// cycle, in ordinal order, then those that duplicate a record kept from the
// previous state, in the order Java's HashMap iterates them, as Java
// reports them.
func WithIncremental(enabled func() bool) DuplicateDataDetectionOption {
	return func(v *DuplicateDataDetectionValidator) { v.incremental = enabled }
}

// NewDuplicateDataDetectionValidator returns a validator detecting records
// of typeName with the same key. Validation fails when the type is
// missing, is not an object type, or (without WithFieldPaths) declares no
// primary key.
func NewDuplicateDataDetectionValidator(typeName string, opts ...DuplicateDataDetectionOption) *DuplicateDataDetectionValidator {
	v := &DuplicateDataDetectionValidator{typeName: typeName}
	for _, opt := range opts {
		opt(v)
	}
	return v
}

// NewDuplicateDataDetectionValidatorForStruct returns a validator for the
// type a struct maps to (see write.StructSchemas), keyed by the primary
// key its `hollow:",key"` tags declare. It fails when the struct declares
// no primary key, as Java's constructor fails for a class without
// @HollowPrimaryKey.
func NewDuplicateDataDetectionValidatorForStruct(prototype any, opts ...DuplicateDataDetectionOption) (*DuplicateDataDetectionValidator, error) {
	s, err := write.StructSchema(prototype)
	if err != nil {
		return nil, fmt.Errorf("duplicate data detection validator: %w", err)
	}
	if len(s.PrimaryKey) == 0 {
		return nil, fmt.Errorf("duplicate data detection validator: struct %T declares no primary key (tag a field `hollow:\",key\"`)", prototype)
	}
	return NewDuplicateDataDetectionValidator(s.Name, opts...), nil
}

// AddValidatorsForSchemaWithPrimaryKey adds a DuplicateDataDetectionValidator
// to p for every object type of its data model that declares a primary
// key, unless p already has one for that type keyed by its primary key
// (Java's addValidatorsForSchemaWithPrimaryKey). The data model must have
// been initialized (or a cycle run).
func AddValidatorsForSchemaWithPrimaryKey(p *producer.Producer) error {
	for _, s := range p.WriteEngine().Schemas() {
		if s.Kind == schema.ObjectKind && len(s.PrimaryKey) > 0 {
			if err := p.AddListener(NewDuplicateDataDetectionValidator(s.Name)); err != nil {
				return err
			}
		}
	}
	return nil
}

// Name returns Java's name of the validator for the type.
func (v *DuplicateDataDetectionValidator) Name() string {
	return duplicateDataDetectionName + "_" + v.typeName
}

// Equal reports whether other validates the same type by the same key, so
// that a producer keeps one of them (Java's equals).
func (v *DuplicateDataDetectionValidator) Equal(other any) bool {
	o, ok := other.(*DuplicateDataDetectionValidator)
	return ok && o != nil && o.typeName == v.typeName && (o.fieldPaths == nil) == (v.fieldPaths == nil) &&
		slices.Equal(o.fieldPaths, v.fieldPaths)
}

// Validate checks the state for duplicate keys.
func (v *DuplicateDataDetectionValidator) Validate(_ context.Context, state *producer.ReadState) producer.ValidationResult {
	v.mu.Lock()
	defer v.mu.Unlock()
	b := producer.NewValidationResult(v.Name()).Detail(detailTypeName, v.typeName)

	fields := v.fieldPaths
	if fields == nil {
		t, ok := state.Engine.Type(v.typeName)
		switch {
		case !ok:
			return b.Failed(fmt.Sprintf(noSchemaFoundMsg, v.typeName))
		case t.Schema.Kind != schema.ObjectKind:
			return b.Failed(fmt.Sprintf(notAnObjectMsg, v.typeName))
		case len(t.Schema.PrimaryKey) == 0:
			return b.Failed(fmt.Sprintf(noPrimaryKeyMsg, v.typeName))
		}
		fields = t.Schema.PrimaryKey
	}
	fieldPaths := "[" + strings.Join(fields, ", ") + "]"
	b.Detail(detailFieldPaths, fieldPaths)

	if v.incremental == nil || !v.incremental() {
		return v.validateFullScan(state, fields, fieldPaths, b)
	}
	previous, _ := state.Previous()
	if v.lagged != nil && (previous != v.laggedEngine || state.Engine.Header.HeaderTags[producer.HeaderTagSchemaChange] == "true") {
		// A restore, skipped validation or schema change leaves the
		// lagged index's ordinals stale.
		v.dropLaggedIndex()
	}
	if v.lagged == nil {
		return v.validateSnapshotBaseline(state, fields, fieldPaths, b)
	}
	return v.validateDelta(state, fields, fieldPaths, b)
}

func (v *DuplicateDataDetectionValidator) validateFullScan(state *producer.ReadState, fields []string, fieldPaths string, b *producer.ValidationResultBuilder) producer.ValidationResult {
	v.dropLaggedIndex()
	idx, err := index.NewUniqueKey(*state.Engine, v.typeName, fields...)
	if err != nil {
		return thrown(v, err)
	}
	return v.checkForDuplicates(idx, fieldPaths, b)
}

func (v *DuplicateDataDetectionValidator) validateSnapshotBaseline(state *producer.ReadState, fields []string, fieldPaths string, b *producer.ValidationResultBuilder) producer.ValidationResult {
	idx, err := index.NewUniqueKey(*state.Engine, v.typeName, fields...)
	if err != nil {
		return thrown(v, err)
	}
	// Validate already sampled the policy for this cycle. The default
	// index policy permits incremental updates without sampling it again.
	if err := idx.ListenForDeltaUpdates(&v.feed); err != nil {
		return b.Error(err)
	}
	v.lagged, v.laggedEngine, v.action = idx, state.Engine, actionBuiltBaseline
	return v.checkForDuplicates(idx, fieldPaths, b)
}

func (v *DuplicateDataDetectionValidator) checkForDuplicates(idx *index.UniqueKey, fieldPaths string, b *producer.ValidationResultBuilder) producer.ValidationResult {
	dups := idx.DuplicateKeys(MaxDisplayedDuplicateKeys)
	if len(dups) == 0 {
		return b.Passed()
	}
	keys := make([]string, len(dups))
	var affected int64
	for i, d := range dups {
		keys[i] = fmt.Sprintf("%s (count=%d)", javafmt.Array(d.Key), d.Count)
		affected += d.Count
	}
	summary := fmt.Sprintf("%d distinct keys that each have duplicate records affecting %d records", len(dups), affected)
	return b.Failed(fmt.Sprintf(duplicateKeysFoundMsg, v.typeName, fieldPaths, formatDuplicateKeys(keys, summary)))
}

func (v *DuplicateDataDetectionValidator) validateDelta(state *producer.ReadState, fields []string, fieldPaths string, b *producer.ValidationResultBuilder) producer.ValidationResult {
	v.action = actionRanDelta
	populated := state.PopulatedOrdinals(v.typeName)
	added := andNot(populated, state.PreviousOrdinals(v.typeName))
	if count(added) == 0 {
		return b.Passed()
	}
	// The keys of the added records, read from the new state; the lagged
	// index reads the previous one.
	addedKeys, err := keysOf(*state.Engine, v.typeName, fields, added)
	if err != nil {
		return thrown(v, err)
	}
	dups, err := findDuplicateKeysInDelta(v.lagged, addedKeys, added, populated)
	if err != nil {
		return thrown(v, err)
	}
	if len(dups) == 0 {
		return b.Passed()
	}
	keys := make([]string, len(dups))
	for i, k := range dups {
		keys[i] = javafmt.Array(k)
	}
	summary := fmt.Sprintf("%d distinct duplicate keys detected", len(dups))
	return b.Failed(fmt.Sprintf(duplicateKeysFoundDeltaMsg, v.typeName, fieldPaths, formatDuplicateKeys(keys, summary)))
}

// findDuplicateKeysInDelta finds the keys an added record shares with
// another added record, or with a record of the previous state (lagged)
// that the new state still holds, up to MaxDisplayedDuplicateKeys of them.
//
// An added key that holds a null the index does not look up (a null INT,
// say; see index.UniqueKey.CheckKey) cannot be checked against the previous
// state, and fails the check with an error, as Java's getMatchingOrdinal
// throws for it, rather than passing unchecked.
func findDuplicateKeysInDelta(lagged, addedKeys *index.UniqueKey, added, populated []uint64) ([][]any, error) {
	type entry struct {
		key      []any
		reported bool
	}
	seen := map[string]*entry{}
	var order []*entry // the added keys, in the order first seen
	var dups [][]any
	for ordinal := range read.PopulatedOrdinals(added) {
		if len(dups) >= MaxDisplayedDuplicateKeys {
			break
		}
		key, ok := addedKeys.RecordKey(ordinal)
		if !ok {
			continue
		}
		ks := keyString(key)
		if e := seen[ks]; e != nil {
			if !e.reported {
				dups = append(dups, key)
				e.reported = true
			}
			continue
		}
		e := &entry{key: key}
		seen[ks] = e
		order = append(order, e)
	}
	// An added key matching a previous record is a duplicate if that
	// record was not removed. Java goes through the keys in the iteration
	// order of the HashMap<List<Object>, Integer> it collected them in.
	hashes := make([]int32, len(order))
	for i, e := range order {
		hashes[i] = javaListHash(e.key)
	}
	for _, i := range javaHashMapOrder(hashes) {
		e := order[i]
		if len(dups) >= MaxDisplayedDuplicateKeys {
			break
		}
		if e.reported {
			continue
		}
		if err := lagged.CheckKey(e.key...); err != nil {
			return nil, fmt.Errorf("cannot look up the key %s of an added record in the previous state: %w", javafmt.Array(e.key), err)
		}
		if matched, ok := lagged.Find(e.key...); ok && isSet(populated, matched) {
			dups = append(dups, e.key)
		}
	}
	return dups, nil
}

// thrown is the result of a validator whose validation fails with err where
// Java's throws: an error, without the details collected so far (the
// producer builds Java's from the exception alone).
func thrown(v producer.Validator, err error) producer.ValidationResult {
	return producer.NewValidationResult(v.Name()).Error(err)
}

func formatDuplicateKeys(keys []string, summary string) string {
	return fmt.Sprintf("%s ... (%s; showing at most %d keys)", strings.Join(keys, ", "), summary, MaxDisplayedDuplicateKeys)
}

func (v *DuplicateDataDetectionValidator) dropLaggedIndex() {
	if v.lagged != nil {
		v.lagged.DetachFromDeltaUpdates()
	}
	v.lagged, v.laggedEngine = nil, nil
}

// OnProducerRestoreStart drops the retained index: the restored state need
// not continue the state it indexes.
func (v *DuplicateDataDetectionValidator) OnProducerRestoreStart(version int64) {
	v.mu.Lock()
	defer v.mu.Unlock()
	if v.lagged != nil {
		slog.Info("incremental duplicate data detection: dropping lagged index due to producer restore",
			"type", v.typeName, "version", version)
		v.dropLaggedIndex()
	}
}

// OnProducerRestoreComplete does nothing.
func (v *DuplicateDataDetectionValidator) OnProducerRestoreComplete(producer.RestoreStatus) {}

// OnNewDeltaChain does nothing.
func (v *DuplicateDataDetectionValidator) OnNewDeltaChain(int64) {}

// OnCycleStart resets what the cycle did with the retained index.
func (v *DuplicateDataDetectionValidator) OnCycleStart(int64) {
	v.mu.Lock()
	defer v.mu.Unlock()
	v.action = actionNone
}

// OnCycleComplete advances the retained index to the announced state after
// a successful incremental cycle, and drops an index built by a cycle that
// failed. A failed incremental cycle leaves the index as it was: the
// producer returns to the state it indexes.
func (v *DuplicateDataDetectionValidator) OnCycleComplete(status producer.Status) {
	v.mu.Lock()
	defer v.mu.Unlock()
	switch {
	case status.Succeeded():
		if v.action != actionRanDelta || v.lagged == nil {
			return
		}
		if status.ReadState == nil {
			v.dropLaggedIndex()
			return
		}
		v.feed.deltaApplied(*status.ReadState.Engine)
		v.laggedEngine = status.ReadState.Engine
		if err := v.lagged.LifecycleError(); err != nil {
			slog.Warn("incremental duplicate data detection: failed to advance lagged index; "+
				"dropping it so the next cycle rebuilds from a snapshot baseline",
				"type", v.typeName, "version", status.Version, "error", err)
			v.dropLaggedIndex()
		}
	case v.action == actionBuiltBaseline:
		v.dropLaggedIndex()
	}
}

// stateFeed hands the producer's states to the index it registers with, as
// a consumer hands its refreshes to the indexes following it.
type stateFeed struct {
	listener consumer.RefreshTransitionListener
}

// AddRefreshTransitionListener registers the index's listener.
func (f *stateFeed) AddRefreshTransitionListener(l consumer.RefreshTransitionListener) {
	f.listener = l
}

// RemoveRefreshTransitionListener unregisters it.
func (f *stateFeed) RemoveRefreshTransitionListener(consumer.RefreshTransitionListener) {
	f.listener = nil
}

// deltaApplied moves the index to engine, the state a delta led to from
// the state it indexes.
func (f *stateFeed) deltaApplied(engine read.Engine) {
	if f.listener != nil {
		f.listener.DeltaApplied(0, 0, engine)
	}
}
