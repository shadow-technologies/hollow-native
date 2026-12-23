// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"bufio"
	"errors"
	"fmt"
	"runtime"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// checkIntegrity reads the snapshot back and, continuing a delta chain,
// checks that the delta takes the previous state to it and the reverse
// delta takes it back (AbstractHollowProducer.checkIntegrity). It returns
// the read state of the new version. The checksums of the two states, and
// the two delta applications, run concurrently.
func (p *Producer) checkIntegrity(ls listeners, version int64, art *artifacts, schemaChanged bool) (result *read.Engine, err error) {
	ls.fire(func(l any) {
		if il, ok := l.(IntegrityCheckListener); ok {
			il.OnIntegrityCheckStart(version)
		}
	})
	start := time.Now()
	defer func() {
		status := Status{Version: version, Err: err, Elapsed: time.Since(start)}
		if result != nil {
			status.ReadState = &ReadState{Version: version, Engine: result}
		}
		ls.fire(func(l any) {
			if il, ok := l.(IntegrityCheckListener); ok {
				il.OnIntegrityCheckComplete(status)
			}
		})
	}()
	pending, err := readSnapshotBlob(art.snapshot)
	if err != nil {
		return nil, fmt.Errorf("%w: read back snapshot: %w", ErrIntegrityCheck, err)
	}
	if p.current == nil {
		return pending, nil
	}
	current := p.current.Engine
	// The types both states have, with their schemas in each, fixed
	// before either changes, so each branch below reads only its own
	// state. Each state is checksummed against the other's schemas
	// (schemas[1] are pending's, schemas[0] current's), as Java's
	// forStateEngineWithCommonSchemas(current, pending) and (pending,
	// current); a delta leaves a state's schemas as they were.
	common, err := commonTypes(current, pending)
	if err != nil {
		return nil, err
	}
	var currentSum, pendingSum int32
	parallel(
		func() { currentSum = typesChecksum(current, common, 1) },
		func() { pendingSum = typesChecksum(pending, common, 0) },
	)
	// Apply deltas to shallow copies. The producer's published engine is
	// shared with readers and must stay unchanged even during validation.
	forward := *current
	var snapshot *read.Engine
	if schemaChanged {
		// Only the snapshot has the new data model. Keep it for the
		// producer rather than the result of applying the forward delta.
		original := *pending
		snapshot = &original
	}
	var forwardErr, reverseErr error
	var forwardSum, reverseSum int32
	parallel(
		func() {
			if forwardErr = applyDeltaBlob(&forward, art.delta); forwardErr == nil {
				forwardSum = typesChecksum(&forward, common, 1)
			}
		},
		func() {
			if reverseErr = applyDeltaBlob(pending, art.reverseDelta); reverseErr == nil {
				reverseSum = typesChecksum(pending, common, 0)
			}
		},
	)
	switch {
	case forwardErr != nil:
		return nil, fmt.Errorf("%w: apply delta %d-%d: %w", ErrIntegrityCheck, p.current.Version, version, forwardErr)
	case forwardSum != pendingSum:
		return nil, fmt.Errorf("%w: delta %d-%d leads to checksum %d, the snapshot's is %d", ErrIntegrityCheck, p.current.Version, version, forwardSum, pendingSum)
	case reverseErr != nil:
		return nil, fmt.Errorf("%w: apply reverse delta %d-%d: %w", ErrIntegrityCheck, version, p.current.Version, reverseErr)
	case reverseSum != currentSum:
		return nil, fmt.Errorf("%w: reverse delta %d-%d leads to checksum %d, the previous state's is %d", ErrIntegrityCheck, version, p.current.Version, reverseSum, currentSum)
	}
	if snapshot != nil {
		return snapshot, nil
	}
	return &forward, nil
}

// noIntegrityCheck returns the read state of the new version without
// checking it (AbstractHollowProducer.noIntegrityCheck).
func (p *Producer) noIntegrityCheck(art *artifacts, schemaChanged bool) (*read.Engine, error) {
	if p.current == nil || schemaChanged {
		pending, err := readSnapshotBlob(art.snapshot)
		if err != nil {
			return nil, fmt.Errorf("read back snapshot: %w", err)
		}
		return pending, nil
	}
	next := *p.current.Engine
	if err := applyDeltaBlob(&next, art.delta); err != nil {
		return nil, fmt.Errorf("apply delta to the previous state: %w", err)
	}
	return &next, nil
}

func readSnapshotBlob(b Blob) (*read.Engine, error) {
	if b == nil {
		return nil, errors.New("no snapshot was staged")
	}
	r, err := openData(b)
	if err != nil {
		return nil, err
	}
	defer r.Close()
	engine, err := read.ReadSnapshot(bufio.NewReaderSize(r, 1<<16))
	if err != nil {
		return nil, err
	}
	return &engine, nil
}

func applyDeltaBlob(state *read.Engine, b Blob) (err error) {
	if b == nil {
		return errors.New("no delta was staged")
	}
	r, err := openData(b)
	if err != nil {
		return err
	}
	defer r.Close()
	return state.ApplyDelta(bufio.NewReaderSize(r, 1<<16))
}

// parallel runs the functions concurrently and waits for them.
func parallel(fns ...func()) {
	var wg sync.WaitGroup
	for _, fn := range fns[1:] {
		wg.Add(1)
		go func() {
			defer wg.Done()
			fn()
		}()
	}
	fns[0]()
	wg.Wait()
}

// commonType is a type two states have, with its schema in each.
type commonType struct {
	name    string
	schemas [2]schema.Schema // in the first state given to commonTypes, and in the second
}

// commonTypes returns the types two states have in common, sorted by name:
// those HollowChecksum.forStateEngineWithCommonSchemas covers, each
// compared over what its two schemas have in common (see
// checksum.ForTypeWithSchema). Java fails the check if a shared type
// changed kind or a collection's schema changed, even for empty types.
func commonTypes(a, b *read.Engine) ([]commonType, error) {
	var common []commonType
	for _, t := range a.Types {
		o, ok := b.Type(t.Schema.Name)
		if !ok {
			continue
		}
		// Coverage depends on the schemas alone: ask with no records.
		if _, ok := checksum.ForTypeWithSchema(read.TypeState{Schema: t.Schema}, o.Schema); !ok {
			return nil, fmt.Errorf("%w: incompatible schemas for %s across the delta chain", ErrIntegrityCheck, t.Schema.Name)
		}
		common = append(common, commonType{name: t.Schema.Name, schemas: [2]schema.Schema{t.Schema, o.Schema}})
	}
	slices.SortFunc(common, func(x, y commonType) int { return strings.Compare(x.name, y.name) })
	return common, nil
}

// typesChecksum is the checksum of the given types of a state (in the
// given order), each against its schema in the other state (schemas[other]
// of each type), with the types' checksums computed concurrently. A type
// the state lacks counts as empty.
func typesChecksum(state *read.Engine, common []commonType, other int) int32 {
	sums := make([]int32, len(common))
	var next atomic.Int64
	var wg sync.WaitGroup
	for range min(runtime.GOMAXPROCS(0), len(common)) {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for i := int(next.Add(1) - 1); i < len(common); i = int(next.Add(1) - 1) {
				if t, ok := state.Type(common[i].name); ok {
					sums[i], _ = checksum.ForTypeWithSchema(t, common[i].schemas[other])
				}
			}
		}()
	}
	wg.Wait()
	var c checksum.Checksum
	for _, s := range sums {
		c.ApplyInt(s)
	}
	return c.Value()
}
