// SPDX-License-Identifier: Apache-2.0

package read_test

import (
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

type transitionBlob struct {
	From int64
	To   int64
	Path string
}

type fakeDataInventory struct {
	Snapshots     map[int64]string
	Deltas        map[int64]transitionBlob
	ReverseDeltas map[int64]transitionBlob
}

type typeSignature struct {
	Kind         string
	EffectiveMax int32
	NumShards    int32
	Populated    int
	Payload      int64
	Digest       uint64
}

type engineSignature map[string]typeSignature

func TestApplyPublicS3FakeDataChainRoundTrip(t *testing.T) {
	dir := os.Getenv("HOLLOW_FAKEDATA_DIR")
	if dir == "" {
		t.Skip("set HOLLOW_FAKEDATA_DIR to run public S3 fake data coverage")
	}

	inventory, err := discoverFakeDataInventory(dir)
	if err != nil {
		t.Fatalf("discover fake data inventory: %v", err)
	}
	startVersion, startSnapshot, err := inventory.lowestSnapshot()
	if err != nil {
		t.Fatalf("lowest snapshot: %v", err)
	}

	snapshotSignatures := map[int64]engineSignature{}
	for version, path := range inventory.Snapshots {
		engine := readSnapshotFile(t, path)
		snapshotSignatures[version] = signatureForEngine(engine)
	}

	engine := readSnapshotFile(t, startSnapshot)
	initialSignature := signatureForEngine(engine)
	if expected := snapshotSignatures[startVersion]; !signaturesEqual(initialSignature, expected) {
		t.Fatalf("initial signature does not match snapshot[%d]: %s", startVersion, signatureDiff(initialSignature, expected))
	}

	currentVersion := startVersion
	for {
		blob, ok := inventory.Deltas[currentVersion]
		if !ok {
			break
		}
		if err := applyDeltaFile(&engine, blob.Path); err != nil {
			t.Fatalf("apply delta %s: %v", filepath.Base(blob.Path), err)
		}
		currentVersion = blob.To
		if expected, ok := snapshotSignatures[currentVersion]; ok {
			got := signatureForEngine(engine)
			if !signaturesEqual(got, expected) {
				t.Fatalf("signature mismatch after forward delta chain at version %d: %s", currentVersion, signatureDiff(got, expected))
			}
		}
	}
	if currentVersion == startVersion {
		t.Fatalf("no forward deltas applied from version %d", startVersion)
	}
	latestVersion := currentVersion

	for currentVersion != startVersion {
		blob, ok := inventory.ReverseDeltas[currentVersion]
		if !ok {
			t.Fatalf("missing reverse delta starting from version %d", currentVersion)
		}
		if err := applyDeltaFile(&engine, blob.Path); err != nil {
			t.Fatalf("apply reverse delta %s: %v", filepath.Base(blob.Path), err)
		}
		currentVersion = blob.To
		if expected, ok := snapshotSignatures[currentVersion]; ok {
			got := signatureForEngine(engine)
			if !signaturesEqual(got, expected) {
				t.Fatalf("signature mismatch after reverse delta chain at version %d: %s", currentVersion, signatureDiff(got, expected))
			}
		}
	}

	roundTripSignature := signatureForEngine(engine)
	if !signaturesEqual(roundTripSignature, initialSignature) {
		t.Fatalf("round-trip signature mismatch after returning from version %d: %s", latestVersion, signatureDiff(roundTripSignature, initialSignature))
	}
}

func discoverFakeDataInventory(dir string) (fakeDataInventory, error) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return fakeDataInventory{}, err
	}
	out := fakeDataInventory{
		Snapshots:     map[int64]string{},
		Deltas:        map[int64]transitionBlob{},
		ReverseDeltas: map[int64]transitionBlob{},
	}
	for _, entry := range entries {
		if entry.IsDir() {
			continue
		}
		name := entry.Name()
		path := filepath.Join(dir, name)
		if strings.HasPrefix(name, "snapshot-") {
			version, err := strconv.ParseInt(strings.TrimPrefix(name, "snapshot-"), 10, 64)
			if err != nil {
				return fakeDataInventory{}, fmt.Errorf("parse snapshot version from %q: %w", name, err)
			}
			out.Snapshots[version] = path
			continue
		}
		if strings.HasPrefix(name, "delta-") {
			blob, err := parseTransitionBlob(path, name, "delta")
			if err != nil {
				return fakeDataInventory{}, err
			}
			out.Deltas[blob.From] = blob
			continue
		}
		if strings.HasPrefix(name, "reversedelta-") {
			blob, err := parseTransitionBlob(path, name, "reversedelta")
			if err != nil {
				return fakeDataInventory{}, err
			}
			out.ReverseDeltas[blob.From] = blob
		}
	}
	if len(out.Snapshots) == 0 {
		return fakeDataInventory{}, fmt.Errorf("no snapshot-* files found in %s", dir)
	}
	if len(out.Deltas) == 0 {
		return fakeDataInventory{}, fmt.Errorf("no delta-* files found in %s", dir)
	}
	if len(out.ReverseDeltas) == 0 {
		return fakeDataInventory{}, fmt.Errorf("no reversedelta-* files found in %s", dir)
	}
	return out, nil
}

func (i fakeDataInventory) lowestSnapshot() (int64, string, error) {
	var (
		found bool
		minV  int64
		path  string
	)
	for version, snapshotPath := range i.Snapshots {
		if !found || version < minV {
			found = true
			minV = version
			path = snapshotPath
		}
	}
	if !found {
		return 0, "", fmt.Errorf("no snapshots available")
	}
	return minV, path, nil
}

func parseTransitionBlob(path, name, prefix string) (transitionBlob, error) {
	body := strings.TrimPrefix(name, prefix+"-")
	parts := strings.Split(body, "-")
	if len(parts) != 2 {
		return transitionBlob{}, fmt.Errorf("invalid %s filename %q", prefix, name)
	}
	fromVersion, err := strconv.ParseInt(parts[0], 10, 64)
	if err != nil {
		return transitionBlob{}, fmt.Errorf("parse %s from-version %q: %w", prefix, parts[0], err)
	}
	toVersion, err := strconv.ParseInt(parts[1], 10, 64)
	if err != nil {
		return transitionBlob{}, fmt.Errorf("parse %s to-version %q: %w", prefix, parts[1], err)
	}
	return transitionBlob{From: fromVersion, To: toVersion, Path: path}, nil
}

func applyDeltaFile(engine *read.Engine, path string) error {
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	return engine.ApplyDelta(f)
}

func signatureForEngine(engine read.Engine) engineSignature {
	signature := make(engineSignature, len(engine.Types))
	for _, typ := range engine.Types {
		switch {
		case typ.Object != nil:
			populated, payload, digest := objectSignature(typ)
			signature[typ.Schema.Name] = typeSignature{
				Kind:         "object",
				EffectiveMax: maxPopulatedObjectOrdinal(typ.Object),
				NumShards:    typ.NumShards,
				Populated:    populated,
				Payload:      payload,
				Digest:       digest,
			}
		case typ.List != nil:
			populated, payload, digest := refListSignature(typ.List)
			signature[typ.Schema.Name] = typeSignature{
				Kind:         "list",
				EffectiveMax: maxPopulatedListOrdinal(typ.List),
				NumShards:    typ.NumShards,
				Populated:    populated,
				Payload:      payload,
				Digest:       digest,
			}
		case typ.Set != nil:
			populated, payload, digest := setSignature(typ.Set)
			signature[typ.Schema.Name] = typeSignature{
				Kind:         "set",
				EffectiveMax: maxPopulatedSetOrdinal(typ.Set),
				NumShards:    typ.NumShards,
				Populated:    populated,
				Payload:      payload,
				Digest:       digest,
			}
		case typ.Map != nil:
			populated, payload, digest := mapSignature(typ.Map)
			signature[typ.Schema.Name] = typeSignature{
				Kind:         "map",
				EffectiveMax: maxPopulatedMapOrdinal(typ.Map),
				NumShards:    typ.NumShards,
				Populated:    populated,
				Payload:      payload,
				Digest:       digest,
			}
		}
	}
	return signature
}

func objectSignature(typ read.TypeState) (int, int64, uint64) {
	h := fnv.New64a()
	populated := 0
	var payload int64
	samples := 0
	for ordinal := int32(0); ordinal <= typ.Object.MaxOrdinal; ordinal++ {
		if !typ.Object.IsPopulated(ordinal) {
			continue
		}
		record := make(map[string]any, len(typ.Schema.Fields))
		for _, field := range typ.Schema.Fields {
			switch field.Type {
			case schema.Reference:
				if value, ok := typ.Object.ReadOrdinal(ordinal, field.Name); ok {
					record[field.Name] = value
				}
			case schema.Int:
				if value, ok := typ.Object.ReadInt(ordinal, field.Name); ok {
					record[field.Name] = value
				}
			case schema.Long:
				if value, ok := typ.Object.ReadLong(ordinal, field.Name); ok {
					record[field.Name] = value
				}
			case schema.Boolean:
				if value, ok := typ.Object.ReadBool(ordinal, field.Name); ok {
					record[field.Name] = value
				}
			case schema.Float:
				if value, ok := typ.Object.ReadFloat(ordinal, field.Name); ok {
					record[field.Name] = value
				}
			case schema.Double:
				if value, ok := typ.Object.ReadDouble(ordinal, field.Name); ok {
					record[field.Name] = value
				}
			case schema.String:
				if value, ok := typ.Object.ReadString(ordinal, field.Name); ok {
					record[field.Name] = value
				}
			case schema.Bytes:
				if value, ok := typ.Object.ReadBytes(ordinal, field.Name); ok {
					record[field.Name] = value
				}
			}
		}
		populated++
		payload += int64(len(record))
		if samples >= 256 {
			continue
		}
		keys := make([]string, 0, len(record))
		for key := range record {
			keys = append(keys, key)
		}
		sort.Strings(keys)
		_, _ = fmt.Fprintf(h, "%d|", ordinal)
		for _, key := range keys {
			_, _ = fmt.Fprintf(h, "%s=%v;", key, record[key])
		}
		samples++
	}
	return populated, payload, h.Sum64()
}

func refListSignature(state *read.ListState) (int, int64, uint64) {
	h := fnv.New64a()
	populated := 0
	var payload int64
	samples := 0
	for ordinal := int32(0); ordinal <= state.MaxOrdinal; ordinal++ {
		if !state.IsPopulated(ordinal) {
			continue
		}
		record := state.Elements(ordinal)
		populated++
		payload += int64(len(record))
		if samples >= 256 {
			continue
		}
		_, _ = fmt.Fprintf(h, "%d=%v|", ordinal, record)
		samples++
	}
	return populated, payload, h.Sum64()
}

func setSignature(state *read.SetState) (int, int64, uint64) {
	h := fnv.New64a()
	populated := 0
	var payload int64
	samples := 0
	for ordinal := int32(0); ordinal <= state.MaxOrdinal; ordinal++ {
		if !state.IsPopulated(ordinal) {
			continue
		}
		record := state.Elements(ordinal)
		populated++
		payload += int64(len(record))
		if samples >= 256 {
			continue
		}
		sorted := append([]int32(nil), record...)
		sort.Slice(sorted, func(i, j int) bool { return sorted[i] < sorted[j] })
		_, _ = fmt.Fprintf(h, "%d=%v|", ordinal, sorted)
		samples++
	}
	return populated, payload, h.Sum64()
}

func mapSignature(state *read.MapState) (int, int64, uint64) {
	h := fnv.New64a()
	populated := 0
	var payload int64
	samples := 0
	for ordinal := int32(0); ordinal <= state.MaxOrdinal; ordinal++ {
		if !state.IsPopulated(ordinal) {
			continue
		}
		record := state.Entries(ordinal)
		populated++
		payload += int64(len(record))
		if samples >= 256 {
			continue
		}
		sorted := append([]read.MapEntry(nil), record...)
		sort.Slice(sorted, func(i, j int) bool {
			if sorted[i].KeyOrdinal == sorted[j].KeyOrdinal {
				return sorted[i].ValueOrdinal < sorted[j].ValueOrdinal
			}
			return sorted[i].KeyOrdinal < sorted[j].KeyOrdinal
		})
		_, _ = fmt.Fprintf(h, "%d=", ordinal)
		for _, entry := range sorted {
			_, _ = fmt.Fprintf(h, "%d:%d;", entry.KeyOrdinal, entry.ValueOrdinal)
		}
		_, _ = fmt.Fprint(h, "|")
		samples++
	}
	return populated, payload, h.Sum64()
}

func signaturesEqual(left, right engineSignature) bool {
	if len(left) != len(right) {
		return false
	}
	for name, ls := range left {
		rs, ok := right[name]
		if !ok || ls != rs {
			return false
		}
	}
	return true
}

func maxPopulatedObjectOrdinal(state *read.ObjectState) int32 {
	for i := state.MaxOrdinal; i >= 0; i-- {
		if state.IsPopulated(i) {
			return i
		}
	}
	return -1
}

func maxPopulatedListOrdinal(state *read.ListState) int32 {
	for i := state.MaxOrdinal; i >= 0; i-- {
		if state.IsPopulated(i) {
			return i
		}
	}
	return -1
}

func maxPopulatedSetOrdinal(state *read.SetState) int32 {
	for i := state.MaxOrdinal; i >= 0; i-- {
		if state.IsPopulated(i) {
			return i
		}
	}
	return -1
}

func maxPopulatedMapOrdinal(state *read.MapState) int32 {
	for i := state.MaxOrdinal; i >= 0; i-- {
		if state.IsPopulated(i) {
			return i
		}
	}
	return -1
}

func signatureDiff(left, right engineSignature) string {
	if len(left) != len(right) {
		return fmt.Sprintf("type count mismatch: got %d want %d", len(left), len(right))
	}
	names := make([]string, 0, len(left))
	for name := range left {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		ls := left[name]
		rs, ok := right[name]
		if !ok {
			return fmt.Sprintf("type %s missing in expected signature", name)
		}
		if ls != rs {
			return fmt.Sprintf("type %s mismatch: got %+v want %+v", name, ls, rs)
		}
	}
	return "unknown mismatch"
}
