// SPDX-License-Identifier: Apache-2.0

package read

import "github.com/shadow-technologies/hollow-native/go/schema"

// Filter selects the types and object fields a snapshot read keeps. The zero
// Filter keeps everything. Build one with NewTypeFilter (Hollow's TypeFilter
// rules), IncludeTypes or IncludeFields.
type Filter struct {
	// IncludeTypes, when non-empty, lists the only types to keep.
	IncludeTypes map[string]bool
	// IncludeFields, per type, lists the only fields to keep.
	IncludeFields map[string]map[string]bool

	rules    []typeFilterRule
	resolved *resolvedTypeFilter
}

// IncludeTypes returns a filter that keeps only the named types.
func IncludeTypes(types ...string) Filter {
	include := make(map[string]bool, len(types))
	for _, typ := range types {
		include[typ] = true
	}
	return Filter{IncludeTypes: include}
}

// IncludeFields returns a filter that keeps only typeName, and of it only
// the named fields.
func IncludeFields(typeName string, fields ...string) Filter {
	include := make(map[string]bool, len(fields))
	for _, field := range fields {
		include[field] = true
	}
	return Filter{IncludeTypes: map[string]bool{typeName: true}, IncludeFields: map[string]map[string]bool{typeName: include}}
}

// IncludesType reports whether the filter keeps the named type.
func (f Filter) IncludesType(name string) bool {
	if f.resolved != nil {
		return f.resolved.includesType(name)
	}
	if len(f.rules) != 0 {
		action, ok := f.lastAction(name, "")
		return ok && action.included()
	}
	return len(f.IncludeTypes) == 0 || f.IncludeTypes[name]
}

// IncludesField reports whether the filter keeps the named field of a type.
func (f Filter) IncludesField(typeName, fieldName string) bool {
	if f.resolved != nil {
		return f.resolved.includesField(typeName, fieldName)
	}
	if len(f.rules) != 0 {
		typeAction, typeMatched := f.lastAction(typeName, "")
		fieldAction, fieldMatched := f.lastAction(typeName, fieldName)
		return (typeMatched && typeAction.included()) || (fieldMatched && fieldAction.included())
	}
	fields := f.IncludeFields[typeName]
	return len(fields) == 0 || fields[fieldName]
}

// resolveWithSchemas expands recursive rules over the schemas of a blob.
func (f Filter) resolveWithSchemas(schemas []schema.Schema) Filter {
	if len(f.rules) == 0 || len(schemas) == 0 {
		return f
	}
	resolved := resolveTypeFilter(f.rules, schemas)
	f.resolved = &resolved
	return f
}

func (f Filter) lastAction(typeName, fieldName string) (typeFilterAction, bool) {
	var (
		last    typeFilterAction
		matched bool
	)
	for _, rule := range f.rules {
		action := rule.apply(typeName, fieldName)
		if action == typeFilterActionNext {
			continue
		}
		last = action
		matched = true
	}
	return last, matched
}
