package diff

import (
	"github.com/shadow-technologies/hollow-native/go/history"
	"github.com/shadow-technologies/hollow-native/go/read"
)

type Result struct {
	TypeChanges []history.TypeChange
}

func Objects(before, after read.Engine) Result {
	result := Result{}
	for _, beforeType := range before.Types {
		if beforeType.Object == nil {
			continue
		}
		change, err := history.DiffObjects(before, after, beforeType.Schema.Name)
		if err != nil {
			continue
		}
		if len(change.Added) != 0 || len(change.Removed) != 0 || len(change.Modified) != 0 {
			result.TypeChanges = append(result.TypeChanges, change)
		}
	}
	for _, afterType := range after.Types {
		if afterType.Object == nil {
			continue
		}
		if _, ok := before.Type(afterType.Schema.Name); ok {
			continue
		}
		change, err := history.DiffObjects(read.Engine{Types: []read.TypeState{{Schema: afterType.Schema, Object: &read.ObjectState{Schema: afterType.Schema}}}}, after, afterType.Schema.Name)
		if err == nil {
			result.TypeChanges = append(result.TypeChanges, change)
		}
	}
	return result
}
