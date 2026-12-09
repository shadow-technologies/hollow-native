package write

import (
	"math"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

type Remap map[string]map[int32]int32

type CompactionConfig struct {
	MinCandidateHoleCostInBytes int64
	MinCandidateHolePercentage  int
}

func (e *Engine) Compact() Remap {
	return e.compactByTargets(nil)
}

func (e *Engine) NeedsCompaction(config CompactionConfig) bool {
	return len(e.compactionTargets(config)) > 0
}

func (e *Engine) CompactWithConfig(config CompactionConfig) Remap {
	return e.compactByTargets(e.compactionTargets(config))
}

func (e *Engine) compactionTargets(config CompactionConfig) map[string]bool {
	targets := map[string]bool{}
	for name, typ := range e.types {
		if isObjectCompactionCandidate(typ, config) {
			targets[name] = true
		}
	}
	for name, typ := range e.lists {
		if isListCompactionCandidate(typ, config) {
			targets[name] = true
		}
	}
	for name, typ := range e.sets {
		if isSetCompactionCandidate(typ, config) {
			targets[name] = true
		}
	}
	for name, typ := range e.maps {
		if isMapCompactionCandidate(typ, config) {
			targets[name] = true
		}
	}
	return targets
}

func (e *Engine) compactByTargets(targets map[string]bool) Remap {
	remap := Remap{}
	for name, typ := range e.types {
		if targets != nil && !targets[name] {
			continue
		}
		next, mapping := compactRecords(typ.Records)
		typ.Records = next
		typ.statsValid = false
		remap[name] = mapping
	}
	for name, typ := range e.lists {
		if targets != nil && !targets[name] {
			continue
		}
		next, mapping := compactRefLists(typ.Records)
		typ.Records = next
		remap[name] = mapping
	}
	for name, typ := range e.sets {
		if targets != nil && !targets[name] {
			continue
		}
		next, mapping := compactRefLists(typ.Records)
		typ.Records = next
		remap[name] = mapping
	}
	for name, typ := range e.maps {
		if targets != nil && !targets[name] {
			continue
		}
		next, mapping := compactMaps(typ.Records)
		typ.Records = next
		remap[name] = mapping
	}
	e.remapReferences(remap)
	return remap
}

func compactRecords(records []Record) ([]Record, map[int32]int32) {
	out := make([]Record, 0, len(records))
	mapping := map[int32]int32{}
	for ordinal, record := range records {
		if record == nil {
			continue
		}
		mapping[int32(ordinal)] = int32(len(out))
		out = append(out, record)
	}
	return out, mapping
}

func compactRefLists(records [][]Ref) ([][]Ref, map[int32]int32) {
	out := make([][]Ref, 0, len(records))
	mapping := map[int32]int32{}
	for ordinal, record := range records {
		if record == nil {
			continue
		}
		mapping[int32(ordinal)] = int32(len(out))
		out = append(out, record)
	}
	return out, mapping
}

func compactMaps(records [][]MapEntry) ([][]MapEntry, map[int32]int32) {
	out := make([][]MapEntry, 0, len(records))
	mapping := map[int32]int32{}
	for ordinal, record := range records {
		if record == nil {
			continue
		}
		mapping[int32(ordinal)] = int32(len(out))
		out = append(out, record)
	}
	return out, mapping
}

func isObjectCompactionCandidate(typ *ObjectType, config CompactionConfig) bool {
	total := len(typ.Records)
	holes := countRecordHoles(typ.Records)
	if total == 0 || holes == 0 {
		return false
	}
	stats, err := calculateStats(typ)
	if err != nil {
		return false
	}
	approxCost := approximateHoleCost(holes, stats.bitsPerRec)
	return candidateByConfig(total, holes, approxCost, config)
}

func isListCompactionCandidate(typ *ListType, config CompactionConfig) bool {
	total := len(typ.Records)
	holes := countRefListHoles(typ.Records)
	if total == 0 || holes == 0 {
		return false
	}
	_, totalElements := maxListElement(typ.Records)
	bitsPerPointer := bitsRequired(uint64(totalElements))
	approxCost := approximateHoleCost(holes, uint64(bitsPerPointer))
	return candidateByConfig(total, holes, approxCost, config)
}

func isSetCompactionCandidate(typ *SetType, config CompactionConfig) bool {
	total := len(typ.Records)
	holes := countRefListHoles(typ.Records)
	if total == 0 || holes == 0 {
		return false
	}
	_, totalBuckets, maxSize := setStats(typ.Records)
	bitsPerPointer := bitsRequired(uint64(totalBuckets))
	bitsPerSize := bitsRequired(uint64(maxSize))
	approxCost := approximateHoleCost(holes, uint64(bitsPerPointer+bitsPerSize))
	return candidateByConfig(total, holes, approxCost, config)
}

func isMapCompactionCandidate(typ *MapType, config CompactionConfig) bool {
	total := len(typ.Records)
	holes := countMapHoles(typ.Records)
	if total == 0 || holes == 0 {
		return false
	}
	_, _, totalBuckets, maxSize := mapStats(typ.Records)
	bitsPerPointer := bitsRequired(uint64(totalBuckets))
	bitsPerSize := bitsRequired(uint64(maxSize))
	approxCost := approximateHoleCost(holes, uint64(bitsPerPointer+bitsPerSize))
	return candidateByConfig(total, holes, approxCost, config)
}

func candidateByConfig(total, holes int, approxCost int64, config CompactionConfig) bool {
	holePercentage := int(float64(holes) / float64(total) * 100)
	return holePercentage > config.MinCandidateHolePercentage && approxCost > config.MinCandidateHoleCostInBytes
}

func approximateHoleCost(holes int, bitsPerOrdinal uint64) int64 {
	return int64(holes) * int64(math.Ceil(float64(bitsPerOrdinal)/8))
}

func countRecordHoles(records []Record) int {
	holes := 0
	for _, record := range records {
		if record == nil {
			holes++
		}
	}
	return holes
}

func countRefListHoles(records [][]Ref) int {
	holes := 0
	for _, record := range records {
		if record == nil {
			holes++
		}
	}
	return holes
}

func countMapHoles(records [][]MapEntry) int {
	holes := 0
	for _, record := range records {
		if record == nil {
			holes++
		}
	}
	return holes
}

func (e *Engine) remapReferences(remap Remap) {
	for _, typ := range e.types {
		remapObjectTypeReferences(typ, remap)
	}
	for _, typ := range e.lists {
		remapListTypeReferences(typ, remap)
	}
	for _, typ := range e.sets {
		remapSetTypeReferences(typ, remap)
	}
	for _, typ := range e.maps {
		remapMapTypeReferences(typ, remap)
	}
}

func remapObjectTypeReferences(typ *ObjectType, remap Remap) {
	for _, record := range typ.Records {
		if record == nil {
			continue
		}
		for _, field := range typ.Schema.Fields {
			if field.Type != schema.Reference {
				continue
			}
			mapping := remap[field.ReferencedType]
			if len(mapping) == 0 {
				continue
			}
			value, ok := record[field.Name]
			if !ok || value == nil {
				continue
			}
			ordinal, ok := refOrdinal(value)
			if !ok {
				continue
			}
			if remapped, ok := mapping[ordinal]; ok {
				record[field.Name] = sameRefType(value, remapped)
			}
		}
	}
}

func remapListTypeReferences(typ *ListType, remap Remap) {
	mapping := remap[typ.Schema.Element]
	if len(mapping) == 0 {
		return
	}
	for recordIdx, record := range typ.Records {
		if record == nil {
			continue
		}
		next := make([]Ref, len(record))
		for i, ref := range record {
			if remapped, ok := mapping[int32(ref)]; ok {
				next[i] = Ref(remapped)
			} else {
				next[i] = ref
			}
		}
		typ.Records[recordIdx] = next
	}
}

func remapSetTypeReferences(typ *SetType, remap Remap) {
	mapping := remap[typ.Schema.Element]
	if len(mapping) == 0 {
		return
	}
	for recordIdx, record := range typ.Records {
		if record == nil {
			continue
		}
		next := make([]Ref, len(record))
		for i, ref := range record {
			if remapped, ok := mapping[int32(ref)]; ok {
				next[i] = Ref(remapped)
			} else {
				next[i] = ref
			}
		}
		typ.Records[recordIdx] = next
	}
}

func remapMapTypeReferences(typ *MapType, remap Remap) {
	keyMapping := remap[typ.Schema.Key]
	valueMapping := remap[typ.Schema.Value]
	if len(keyMapping) == 0 && len(valueMapping) == 0 {
		return
	}
	for recordIdx, record := range typ.Records {
		if record == nil {
			continue
		}
		next := make([]MapEntry, len(record))
		for i, entry := range record {
			remapped := entry
			if newKey, ok := keyMapping[int32(entry.Key)]; ok {
				remapped.Key = Ref(newKey)
			}
			if newValue, ok := valueMapping[int32(entry.Value)]; ok {
				remapped.Value = Ref(newValue)
			}
			next[i] = remapped
		}
		typ.Records[recordIdx] = next
	}
}

func refOrdinal(value any) (int32, bool) {
	switch v := value.(type) {
	case Ref:
		return int32(v), true
	case int:
		return int32(v), true
	case int32:
		return v, true
	case int64:
		return int32(v), true
	default:
		return 0, false
	}
}

func sameRefType(original any, ordinal int32) any {
	switch original.(type) {
	case Ref:
		return Ref(ordinal)
	case int:
		return int(ordinal)
	case int64:
		return int64(ordinal)
	default:
		return ordinal
	}
}
