// SPDX-License-Identifier: Apache-2.0

package godriver

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/parity/scenario"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type benchPhase struct {
	Ops int64   `json:"ops"`
	Ns  []int64 `json:"ns"`
}

// benchResult is the measurement record every driver writes for a workload.
type benchResult struct {
	Workload  string                 `json:"workload"`
	Phases    map[string]*benchPhase `json:"phases"`
	Counters  map[string]int64       `json:"counters"`
	HeapBytes int64                  `json:"heapBytes"`
	// PeakRSSBytes is the process's peak resident set size, or -1 where the
	// kernel does not expose it (the suite then uses the exit rusage).
	PeakRSSBytes int64  `json:"peakRssBytes"`
	Digest       string `json:"digest"`
}

// peakRSS reads the kernel's high-water mark for this process, or -1 where
// /proc is unavailable.
func peakRSS() int64 {
	const field = "VmHWM:"
	data, err := os.ReadFile("/proc/self/status")
	if err != nil {
		return -1
	}
	for _, line := range strings.Split(string(data), "\n") {
		if rest, ok := strings.CutPrefix(line, field); ok {
			var kb int64
			if _, err := fmt.Sscan(strings.TrimSuffix(strings.TrimSpace(rest), "kB"), &kb); err == nil {
				return kb * 1024
			}
		}
	}
	return -1
}

// bench --workload W --out FILE [--blobs DIR --snapshot V --deltas V1-V2,...]
// [--scenario FILE] [--type T --field F] [--iterations N]
//
// The workloads and digests are specified in parity/README.md.
func bench(a arguments) error {
	workload, err := a.require("workload")
	if err != nil {
		return err
	}
	out, err := a.require("out")
	if err != nil {
		return err
	}
	iterations, err := a.int("iterations", 5)
	if err != nil {
		return err
	}
	r := &benchResult{Workload: workload, Phases: map[string]*benchPhase{}, Counters: map[string]int64{}, HeapBytes: -1}
	var digest uint64
	switch workload {
	case "load-snapshot":
		digest, err = benchLoad(a, int(iterations), r)
	case "apply-deltas":
		digest, err = benchApply(a, int(iterations), r)
	case "read-all":
		digest, err = benchReadAll(a, int(iterations), r)
	case "primary-key-index":
		digest, err = benchPrimaryKey(a, int(iterations), r)
	case "hash-index":
		digest, err = benchHash(a, int(iterations), r)
	case "produce":
		digest, err = benchProduce(a, int(iterations), r)
	case "populate-concurrent":
		digest, err = benchPopulateConcurrent(a, int(iterations), r)
	default:
		err = fmt.Errorf("unknown workload %s", workload)
	}
	if err != nil {
		return err
	}
	r.Digest = fmt.Sprint(digest)
	r.PeakRSSBytes = peakRSS()
	data, err := json.Marshal(r)
	if err != nil {
		return err
	}
	return os.WriteFile(out, append(data, '\n'), 0o644)
}

func benchLoadSnapshot(a arguments) (read.Engine, error) {
	blobs, err := a.require("blobs")
	if err != nil {
		return read.Engine{}, err
	}
	version, err := a.require("snapshot")
	if err != nil {
		return read.Engine{}, err
	}
	f, err := os.Open(filepath.Join(blobs, "snapshot-"+version))
	if err != nil {
		return read.Engine{}, err
	}
	defer f.Close()
	return read.ReadSnapshot(bufio.NewReaderSize(f, 1<<16))
}

func usedHeap() int64 {
	var m runtime.MemStats
	for i := 0; i < 3; i++ {
		runtime.GC()
	}
	runtime.ReadMemStats(&m)
	return int64(m.HeapAlloc)
}

func benchLoad(a arguments, iterations int, r *benchResult) (uint64, error) {
	phase := &benchPhase{Ops: 1}
	r.Phases["load"] = phase
	var engine read.Engine
	for i := 0; i < iterations; i++ {
		engine = read.Engine{}
		start := time.Now()
		loaded, err := benchLoadSnapshot(a)
		if err != nil {
			return 0, err
		}
		phase.Ns = append(phase.Ns, time.Since(start).Nanoseconds())
		engine = loaded
	}
	r.HeapBytes = usedHeap()
	digest, _ := scan(engine)
	runtime.KeepAlive(engine)
	return digest, nil
}

func benchApply(a arguments, iterations int, r *benchResult) (uint64, error) {
	blobs, _ := a.require("blobs")
	deltaList, err := a.require("deltas")
	if err != nil {
		return 0, err
	}
	deltas := strings.Split(deltaList, ",")
	phase := &benchPhase{Ops: int64(len(deltas))}
	r.Phases["apply"] = phase
	var engine read.Engine
	for i := 0; i < iterations; i++ {
		loaded, err := benchLoadSnapshot(a)
		if err != nil {
			return 0, err
		}
		engine = loaded
		start := time.Now()
		for _, delta := range deltas {
			f, err := os.Open(filepath.Join(blobs, "delta-"+delta))
			if err != nil {
				return 0, err
			}
			err = engine.ApplyDelta(bufio.NewReaderSize(f, 1<<16))
			f.Close()
			if err != nil {
				return 0, fmt.Errorf("apply delta %s: %w", delta, err)
			}
		}
		phase.Ns = append(phase.Ns, time.Since(start).Nanoseconds())
	}
	r.HeapBytes = usedHeap()
	digest, _ := scan(engine)
	runtime.KeepAlive(engine)
	return digest, nil
}

func benchReadAll(a arguments, iterations int, r *benchResult) (uint64, error) {
	engine, err := benchLoadSnapshot(a)
	if err != nil {
		return 0, err
	}
	phase := &benchPhase{}
	r.Phases["scan"] = phase
	var digest uint64
	for i := 0; i < iterations; i++ {
		start := time.Now()
		digest, phase.Ops = scan(engine)
		phase.Ns = append(phase.Ns, time.Since(start).Nanoseconds())
	}
	r.HeapBytes = usedHeap()
	runtime.KeepAlive(engine)
	return digest, nil
}

// scan reads every field of every populated record, folding the values into
// a digest (the algorithm is specified in parity/README.md), and returns the
// digest and the number of values read.
func scan(engine read.Engine) (digest uint64, ops int64) {
	types := append([]read.TypeState(nil), engine.Types...)
	sort.Slice(types, func(i, j int) bool { return types[i].Schema.Name < types[j].Schema.Name })
	const null = 7
	d := uint64(0)
	for _, t := range types {
		switch {
		case t.Object != nil:
			o := t.Object
			fields := t.Schema.Fields
			forEachOrdinal(o.Populated, func(ordinal int32) {
				for f := range fields {
					v := uint64(null)
					switch fields[f].Type {
					case schema.Int:
						if x, ok := o.ReadIntByIndex(ordinal, f); ok {
							v = uint64(int64(x))
						}
					case schema.Long:
						if x, ok := o.ReadLongByIndex(ordinal, f); ok {
							v = uint64(x)
						}
					case schema.Reference:
						if x, ok := o.ReadOrdinalByIndex(ordinal, f); ok && x >= 0 {
							v = uint64(x)
						}
					case schema.Boolean:
						if x, ok := o.ReadBoolByIndex(ordinal, f); ok {
							if x {
								v = 1
							} else {
								v = 2
							}
						}
					case schema.Float:
						if x, ok := o.ReadFloatByIndex(ordinal, f); ok {
							v = uint64(float32bits(x))
						}
					case schema.Double:
						if x, ok := o.ReadDoubleByIndex(ordinal, f); ok {
							v = float64bits(x)
						}
					case schema.String:
						if x, ok := o.ReadStringByIndex(ordinal, f); ok {
							v = 1000 + uint64(utf8.RuneCountInString(x))
						}
					default:
						if x, ok := o.ReadBytesByIndex(ordinal, f); ok {
							v = 1000 + uint64(len(x))
						}
					}
					d = d*31 + v
				}
				ops += int64(len(fields))
			})
		case t.List != nil:
			forEachOrdinal(t.List.Populated, func(ordinal int32) {
				elements := t.List.Elements(ordinal)
				d = d*31 + uint64(len(elements))
				for _, e := range elements {
					d = d*31 + uint64(e)
				}
				ops += int64(len(elements)) + 1
			})
		case t.Set != nil:
			forEachOrdinal(t.Set.Populated, func(ordinal int32) {
				elements := t.Set.Elements(ordinal)
				var sum uint64
				for _, e := range elements {
					sum += uint64(e)
				}
				d = (d*31+uint64(len(elements)))*31 + sum
				ops += int64(len(elements)) + 1
			})
		case t.Map != nil:
			forEachOrdinal(t.Map.Populated, func(ordinal int32) {
				entries := t.Map.Entries(ordinal)
				var sum uint64
				for _, e := range entries {
					sum += uint64(e.KeyOrdinal)*31 + uint64(e.ValueOrdinal)
				}
				d = (d*31+uint64(len(entries)))*31 + sum
				ops += int64(len(entries)) + 1
			})
		}
	}
	return d, ops
}

func benchPrimaryKey(a arguments, iterations int, r *benchResult) (uint64, error) {
	engine, err := benchLoadSnapshot(a)
	if err != nil {
		return 0, err
	}
	typeName, _ := a.require("type")
	field, err := a.require("field")
	if err != nil {
		return 0, err
	}
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return 0, fmt.Errorf("no object type %s", typeName)
	}
	fieldIdx := typ.Object.FieldIndex(field)
	// Keys: every live value of the (long) key field, each followed by a
	// guaranteed miss.
	var keys []int64
	forEachOrdinal(typ.Object.Populated, func(ordinal int32) {
		key, _ := typ.Object.ReadLongByIndex(ordinal, fieldIdx)
		keys = append(keys, key, -key-1)
	})
	build := &benchPhase{Ops: 1}
	lookup := &benchPhase{Ops: int64(len(keys))}
	r.Phases["build"], r.Phases["lookup"] = build, lookup
	var digest uint64
	var idx *index.UniqueKey
	for i := 0; i < iterations; i++ {
		if i > 0 {
			// A fresh state per iteration, so no build reuses earlier work.
			if engine, err = benchLoadSnapshot(a); err != nil {
				return 0, err
			}
		}
		start := time.Now()
		if idx, err = index.NewUniqueKey(engine, typeName, field); err != nil {
			return 0, err
		}
		build.Ns = append(build.Ns, time.Since(start).Nanoseconds())
		d := uint64(0)
		start = time.Now()
		for _, key := range keys {
			ordinal, found := idx.Find(key)
			if !found {
				ordinal = -1
			}
			d = d*31 + uint64(int64(ordinal))
		}
		lookup.Ns = append(lookup.Ns, time.Since(start).Nanoseconds())
		digest = d
	}
	// Index memory: a fresh state without the index, then with it.
	idx = nil
	if engine, err = benchLoadSnapshot(a); err != nil {
		return 0, err
	}
	base := usedHeap()
	if idx, err = index.NewUniqueKey(engine, typeName, field); err != nil {
		return 0, err
	}
	r.HeapBytes = usedHeap()
	r.Counters["indexHeapBytes"] = r.HeapBytes - base
	runtime.KeepAlive(idx)
	runtime.KeepAlive(engine)
	return digest, nil
}

func benchHash(a arguments, iterations int, r *benchResult) (uint64, error) {
	engine, err := benchLoadSnapshot(a)
	if err != nil {
		return 0, err
	}
	typeName, _ := a.require("type")
	field, err := a.require("field")
	if err != nil {
		return 0, err
	}
	typ, ok := engine.Type(typeName)
	if !ok || typ.Object == nil {
		return 0, fmt.Errorf("no object type %s", typeName)
	}
	fieldIdx := typ.Object.FieldIndex(field)
	// Keys: the (int) field value of every live record, so hot values are
	// looked up often.
	var keys []int32
	forEachOrdinal(typ.Object.Populated, func(ordinal int32) {
		key, _ := typ.Object.ReadIntByIndex(ordinal, fieldIdx)
		keys = append(keys, key)
	})
	build := &benchPhase{Ops: 1}
	lookup := &benchPhase{Ops: int64(len(keys))}
	r.Phases["build"], r.Phases["lookup"] = build, lookup
	var digest uint64
	var idx *index.HashIndex
	for i := 0; i < iterations; i++ {
		if i > 0 {
			// A fresh state per iteration, so no build reuses earlier work.
			if engine, err = benchLoadSnapshot(a); err != nil {
				return 0, err
			}
		}
		start := time.Now()
		if idx, err = index.NewHashIndex(engine, typeName, "", field); err != nil {
			return 0, err
		}
		build.Ns = append(build.Ns, time.Since(start).Nanoseconds())
		d := uint64(0)
		start = time.Now()
		for _, key := range keys {
			matches := idx.FindMatches(key)
			if matches.Len() == 0 {
				d = d*31 + 7
				continue
			}
			var sum uint64
			for o := range matches.All() {
				sum += uint64(o)
			}
			d = (d*31+uint64(matches.Len()))*31 + sum
		}
		lookup.Ns = append(lookup.Ns, time.Since(start).Nanoseconds())
		digest = d
	}
	// Index memory: a fresh state without the index, then with it.
	idx = nil
	if engine, err = benchLoadSnapshot(a); err != nil {
		return 0, err
	}
	base := usedHeap()
	if idx, err = index.NewHashIndex(engine, typeName, "", field); err != nil {
		return 0, err
	}
	r.HeapBytes = usedHeap()
	r.Counters["indexHeapBytes"] = r.HeapBytes - base
	runtime.KeepAlive(idx)
	runtime.KeepAlive(engine)
	return digest, nil
}

// benchProduce produces the scenario's first two cycles with the write
// engine: populate + snapshot, then populate + delta + reverse delta.
// Parsing the scenario is not timed.
func benchProduce(a arguments, iterations int, r *benchResult) (uint64, error) {
	scenarioPath, err := a.require("scenario")
	if err != nil {
		return 0, err
	}
	// Only the first two cycles are produced, so only they are loaded.
	scn, err := scenario.LoadScenarioCycles(scenarioPath, 2)
	if err != nil {
		return 0, err
	}
	schemas, err := schema.ParseAll(scn.Schema)
	if err != nil {
		return 0, err
	}
	snapshot := &benchPhase{Ops: int64(len(scn.Cycles[0].Records))}
	r.Phases["snapshot-cycle"] = snapshot
	var delta *benchPhase
	if len(scn.Cycles) > 1 {
		delta = &benchPhase{Ops: int64(len(scn.Cycles[1].Records))}
		r.Phases["delta-cycle"] = delta
	}
	// The parsed input dwarfs the write state, so memory is reported as
	// growth over it.
	baseHeap := usedHeap()
	var retained *write.Engine
	var digest uint64
	for i := 0; i < iterations; i++ {
		retained = nil
		var out bytes.Buffer
		engine := write.New()
		retained = engine
		if err := registerTypes(engine, scn, schemas); err != nil {
			return 0, err
		}
		start := time.Now()
		if err := populate(engine, schemas, scn.Cycles[0].Records); err != nil {
			return 0, err
		}
		if err := engine.WriteSnapshot(&out); err != nil {
			return 0, err
		}
		snapshot.Ns = append(snapshot.Ns, time.Since(start).Nanoseconds())
		r.Counters["snapshotBytes"] = int64(out.Len())
		digest = digest*31 + uint64(populatedTotal(engine, schemas))
		if delta == nil {
			continue
		}
		out.Reset()
		start = time.Now()
		engine.PrepareForNextCycle()
		if err := populate(engine, schemas, scn.Cycles[1].Records); err != nil {
			return 0, err
		}
		if err := engine.WriteDelta(&out); err != nil {
			return 0, err
		}
		deltaBytes := out.Len()
		if err := engine.WriteReverseDelta(&out); err != nil {
			return 0, err
		}
		delta.Ns = append(delta.Ns, time.Since(start).Nanoseconds())
		r.Counters["deltaBytes"] = int64(deltaBytes)
		r.Counters["reverseDeltaBytes"] = int64(out.Len() - deltaBytes)
		digest = digest*31 + uint64(populatedTotal(engine, schemas))
	}
	r.HeapBytes = max(1, usedHeap()-baseHeap)
	runtime.KeepAlive(retained)
	// Keep the input reachable to here, so it is in both heap readings.
	r.Counters["inputRecords"] = int64(len(scn.Cycles[0].Records))
	if delta != nil {
		r.Counters["inputRecords"] += int64(len(scn.Cycles[1].Records))
	}
	return digest, nil
}

// benchPopulateConcurrent populates one write state with the scenario's
// first cycle from one goroutine and then, into a fresh state, from
// --workers goroutines that each add a contiguous share of the records, the
// way a producer populates in parallel. Parsing the scenario is not timed.
func benchPopulateConcurrent(a arguments, iterations int, r *benchResult) (uint64, error) {
	scenarioPath, err := a.require("scenario")
	if err != nil {
		return 0, err
	}
	workers, err := a.int("workers", 4)
	if err != nil {
		return 0, err
	}
	scn, err := scenario.LoadScenarioCycles(scenarioPath, 1)
	if err != nil {
		return 0, err
	}
	schemas, err := schema.ParseAll(scn.Schema)
	if err != nil {
		return 0, err
	}
	records := scn.Cycles[0].Records
	single := &benchPhase{Ops: int64(len(records))}
	parallel := &benchPhase{Ops: int64(len(records))}
	r.Phases["populate, 1 worker"] = single
	r.Phases[fmt.Sprintf("populate, %d workers", workers)] = parallel
	run := func(n int) (time.Duration, *write.Engine, error) {
		engine := write.New()
		if err := registerTypes(engine, scn, schemas); err != nil {
			return 0, nil, err
		}
		errs := make([]error, n)
		var wg sync.WaitGroup
		start := time.Now()
		for w := 0; w < n; w++ {
			share := records[len(records)*w/n : len(records)*(w+1)/n]
			wg.Add(1)
			go func() {
				defer wg.Done()
				errs[w] = populate(engine, schemas, share)
			}()
		}
		wg.Wait()
		elapsed := time.Since(start)
		for _, err := range errs {
			if err != nil {
				return 0, nil, err
			}
		}
		return elapsed, engine, nil
	}
	var digest int64
	for i := 0; i < iterations; i++ {
		elapsed, engine, err := run(1)
		if err != nil {
			return 0, err
		}
		single.Ns = append(single.Ns, elapsed.Nanoseconds())
		want := populatedTotal(engine, schemas)
		if elapsed, engine, err = run(int(workers)); err != nil {
			return 0, err
		}
		parallel.Ns = append(parallel.Ns, elapsed.Nanoseconds())
		// However the adds interleave, the same records must result.
		if got := populatedTotal(engine, schemas); got != want {
			return 0, fmt.Errorf("concurrent population produced %d records, sequential %d", got, want)
		}
		digest = want
	}
	r.Counters["inputRecords"] = int64(len(records))
	return uint64(digest), nil
}

// populatedTotal is the number of distinct records a write state holds.
func populatedTotal(engine *write.Engine, schemas []schema.Schema) int64 {
	var n int64
	for _, s := range schemas {
		n += int64(engine.PopulatedCount(s.Name))
	}
	return n
}
