package write

func (e *Engine) Clone() *Engine {
	if e == nil {
		return nil
	}
	out := &Engine{
		types: map[string]*ObjectType{},
		lists: map[string]*ListType{},
		sets:  map[string]*SetType{},
		maps:  map[string]*MapType{},
		order: append([]string(nil), e.order...),

		snapshotSizeHint: e.snapshotSizeHint,
	}
	for name, typ := range e.types {
		out.types[name] = cloneObjectType(typ)
	}
	for name, typ := range e.lists {
		out.lists[name] = cloneListType(typ)
	}
	for name, typ := range e.sets {
		out.sets[name] = cloneSetType(typ)
	}
	for name, typ := range e.maps {
		out.maps[name] = cloneMapType(typ)
	}
	return out
}

func cloneObjectType(typ *ObjectType) *ObjectType {
	if typ == nil {
		return nil
	}
	records := make([]Record, len(typ.Records))
	for i, record := range typ.Records {
		if record == nil {
			continue
		}
		copied := make(Record, len(record))
		for key, value := range record {
			copied[key] = cloneRecordValue(value)
		}
		records[i] = copied
	}
	return &ObjectType{
		Schema:    typ.Schema,
		Records:   records,
		NumShards: typ.NumShards,

		statsValid:      typ.statsValid,
		statsRecordSize: typ.statsRecordSize,
		statsCache:      typ.statsCache,
	}
}

func cloneListType(typ *ListType) *ListType {
	if typ == nil {
		return nil
	}
	records := make([][]Ref, len(typ.Records))
	for i, record := range typ.Records {
		if record == nil {
			continue
		}
		records[i] = append([]Ref(nil), record...)
	}
	return &ListType{
		Schema:    typ.Schema,
		Records:   records,
		NumShards: typ.NumShards,
		Restored:  typ.Restored,
	}
}

func cloneSetType(typ *SetType) *SetType {
	if typ == nil {
		return nil
	}
	records := make([][]Ref, len(typ.Records))
	for i, record := range typ.Records {
		if record == nil {
			continue
		}
		records[i] = append([]Ref(nil), record...)
	}
	return &SetType{
		Schema:    typ.Schema,
		Records:   records,
		NumShards: typ.NumShards,
		Restored:  typ.Restored,
	}
}

func cloneMapType(typ *MapType) *MapType {
	if typ == nil {
		return nil
	}
	records := make([][]MapEntry, len(typ.Records))
	for i, record := range typ.Records {
		if record == nil {
			continue
		}
		records[i] = append([]MapEntry(nil), record...)
	}
	return &MapType{
		Schema:    typ.Schema,
		Records:   records,
		NumShards: typ.NumShards,
		Restored:  typ.Restored,
	}
}

func cloneRecordValue(value any) any {
	switch v := value.(type) {
	case []byte:
		return append([]byte(nil), v...)
	default:
		return v
	}
}
