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
	common := commonTypes(current, pending)
	var currentSum, pendingSum int32
	parallel(
		func() { currentSum = typesChecksum(current, common, 1) },
		func() { pendingSum = typesChecksum(pending, common, 0) },
	)
	var forwardErr, reverseErr error
	var forwardSum, reverseSum int32
	parallel(
		func() {
			if forwardErr = applyDeltaBlob(current, art.delta); forwardErr == nil {
				forwardSum = typesChecksum(current, common, 1)
			}
		},
		func() {
			if reverseErr = applyDeltaBlob(pending, art.reverseDelta); reverseErr == nil {
				reverseSum = typesChecksum(pending, common, 0)
			}
		},
	)
	// current may now hold the new version; until the check passes, put
	// it back on failure.
	fail := func(cause error) (*read.Engine, error) {
		if forwardErr == nil && applyDeltaBlob(current, art.reverseDelta) != nil {
			p.current = nil // cannot return to the previous version
		}
		return nil, fmt.Errorf("%w: %w", ErrIntegrityCheck, cause)
	}
	switch {
	case forwardErr != nil:
		return fail(fmt.Errorf("apply delta %d-%d: %w", p.current.Version, version, forwardErr))
	case forwardSum != pendingSum:
		return fail(fmt.Errorf("delta %d-%d leads to checksum %d, the snapshot's is %d", p.current.Version, version, forwardSum, pendingSum))
	case reverseErr != nil:
		return fail(fmt.Errorf("apply reverse delta %d-%d: %w", version, p.current.Version, reverseErr))
	case reverseSum != currentSum:
		return fail(fmt.Errorf("reverse delta %d-%d leads to checksum %d, the previous state's is %d", version, p.current.Version, reverseSum, currentSum))
	}
	if !schemaChanged {
		// current now holds the new version; pending, back at the previous
		// version, is dropped.
		return current, nil
	}
	// The previous state's read engine lacks the new data model; undo both
	// applications and keep the snapshot's state.
	if err := applyDeltaBlob(current, art.reverseDelta); err != nil {
		p.current = nil
	}
	if err := applyDeltaBlob(pending, art.delta); err != nil {
		return nil, fmt.Errorf("%w: re-apply delta to the snapshot's state: %w", ErrIntegrityCheck, err)
	}
	return pending, nil
}

// noIntegrityCheck returns the read state of the new version without
// checking it (AbstractHollowProducer.noIntegrityCheck).
func (p *Producer) noIntegrityCheck(art *artifacts, schemaChanged bool) (*read.Engine, error) {
	if p.current == nil || (schemaChanged && art.snapshot != nil) {
		pending, err := readSnapshotBlob(art.snapshot)
		if err != nil {
			return nil, fmt.Errorf("read back snapshot: %w", err)
		}
		return pending, nil
	}
	if err := applyDeltaBlob(p.current.Engine, art.delta); err != nil {
		p.current = nil
		return nil, fmt.Errorf("apply delta to the previous state: %w", err)
	}
	return p.current.Engine, nil
}

// rollBack returns the read state to the previous version after a failed
// validation or announcement.
func (p *Producer) rollBack(pending *read.Engine, art *artifacts) {
	if p.current != nil && pending == p.current.Engine && art.reverseDelta != nil {
		if err := applyDeltaBlob(pending, art.reverseDelta); err != nil {
			p.current = nil
		}
	}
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
// checksum.ForTypeWithSchema). A type of another kind in each, or a list,
// set or map type whose schemas differ, is left out, where Java throws.
func commonTypes(a, b *read.Engine) []commonType {
	var common []commonType
	for _, t := range a.Types {
		o, ok := b.Type(t.Schema.Name)
		if !ok {
			continue
		}
		// Coverage depends on the schemas alone: ask with no records.
		if _, ok := checksum.ForTypeWithSchema(read.TypeState{Schema: t.Schema}, o.Schema); !ok {
			continue
		}
		common = append(common, commonType{name: t.Schema.Name, schemas: [2]schema.Schema{t.Schema, o.Schema}})
	}
	slices.SortFunc(common, func(x, y commonType) int { return strings.Compare(x.name, y.name) })
	return common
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

// commonChecksum is the checksum of the types a state has in common with
// another.
func commonChecksum(state, other *read.Engine) int32 {
	return typesChecksum(state, commonTypes(state, other), 1)
}
