package write

import (
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

func RestoreFromRead(engine read.Engine) (*Engine, error) {
	out := New()
	for _, typ := range engine.Types {
		if err := out.AddTypeWithShards(typ.Schema, typ.NumShards); err != nil {
			return nil, err
		}
	}
	for _, typ := range engine.Types {
		switch {
		case typ.Object != nil:
			if err := restoreObject(out, typ); err != nil {
				return nil, err
			}
		case typ.List != nil:
			out.lists[typ.Schema.Name].Restored = typ.List
			for ordinal := int32(0); ordinal < int32(len(typ.List.Populated)*64); ordinal++ {
				if !isPopulated(typ.List.Populated, ordinal) {
					continue
				}
				elements := typ.List.Elements(ordinal)
				refs := make([]Ref, len(elements))
				for i, element := range elements {
					refs[i] = Ref(element)
				}
				if _, err := out.AddList(typ.Schema.Name, refs); err != nil {
					return nil, err
				}
			}
		case typ.Set != nil:
			out.sets[typ.Schema.Name].Restored = typ.Set
			for ordinal := int32(0); ordinal < int32(len(typ.Set.Populated)*64); ordinal++ {
				if !isPopulated(typ.Set.Populated, ordinal) {
					continue
				}
				elements := typ.Set.Elements(ordinal)
				refs := make([]Ref, len(elements))
				for i, element := range elements {
					refs[i] = Ref(element)
				}
				if _, err := out.AddSet(typ.Schema.Name, refs); err != nil {
					return nil, err
				}
			}
		case typ.Map != nil:
			out.maps[typ.Schema.Name].Restored = typ.Map
			for ordinal := int32(0); ordinal < int32(len(typ.Map.Populated)*64); ordinal++ {
				if !isPopulated(typ.Map.Populated, ordinal) {
					continue
				}
				entries := typ.Map.Entries(ordinal)
				outEntries := make([]MapEntry, len(entries))
				for i, entry := range entries {
					outEntries[i] = MapEntry{Key: Ref(entry.KeyOrdinal), Value: Ref(entry.ValueOrdinal)}
				}
				if _, err := out.AddMap(typ.Schema.Name, outEntries); err != nil {
					return nil, err
				}
			}
		}
	}
	return out, nil
}

func restoreObject(out *Engine, typ read.TypeState) error {
	for ordinal := int32(0); ordinal <= typ.Object.MaxOrdinal; ordinal++ {
		if !isPopulated(typ.Object.Populated, ordinal) {
			return fmt.Errorf("restore currently requires compact populated ordinals for %s", typ.Schema.Name)
		}
		record := Record{}
		for _, field := range typ.Schema.Fields {
			switch field.Type {
			case schema.Reference:
				value, ok := typ.Object.ReadOrdinal(ordinal, field.Name)
				if ok {
					record[field.Name] = value
				}
			case schema.Int:
				value, ok := typ.Object.ReadInt(ordinal, field.Name)
				if ok {
					record[field.Name] = value
				}
			case schema.Long:
				value, ok := typ.Object.ReadLong(ordinal, field.Name)
				if ok {
					record[field.Name] = value
				}
			case schema.Boolean:
				value, ok := typ.Object.ReadBool(ordinal, field.Name)
				if ok {
					record[field.Name] = value
				}
			case schema.Float:
				value, ok := typ.Object.ReadFloat(ordinal, field.Name)
				if ok {
					record[field.Name] = value
				}
			case schema.Double:
				value, ok := typ.Object.ReadDouble(ordinal, field.Name)
				if ok {
					record[field.Name] = value
				}
			case schema.String:
				value, ok := typ.Object.ReadString(ordinal, field.Name)
				if ok {
					record[field.Name] = value
				}
			case schema.Bytes:
				value, ok := typ.Object.ReadBytes(ordinal, field.Name)
				if ok {
					record[field.Name] = value
				}
			}
		}
		if _, err := out.Add(typ.Schema.Name, record); err != nil {
			return err
		}
	}
	return nil
}

func isPopulated(words []uint64, ordinal int32) bool {
	word := int(ordinal / 64)
	bit := uint(ordinal % 64)
	return word >= 0 && word < len(words) && words[word]&(uint64(1)<<bit) != 0
}
