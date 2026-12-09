package read

import "github.com/shadow-technologies/hollow-native/go/schema"

type typeFilterAction uint8

const (
	typeFilterActionNext typeFilterAction = iota
	typeFilterActionInclude
	typeFilterActionIncludeRecursive
	typeFilterActionExclude
	typeFilterActionExcludeRecursive
)

func (a typeFilterAction) included() bool {
	return a == typeFilterActionInclude || a == typeFilterActionIncludeRecursive
}

func (a typeFilterAction) recursive() bool {
	return a == typeFilterActionIncludeRecursive || a == typeFilterActionExcludeRecursive
}

type typeFilterRule struct {
	global    bool
	typeName  string
	fieldName string
	hasField  bool
	action    typeFilterAction
}

func (r typeFilterRule) apply(typeName, fieldName string) typeFilterAction {
	switch {
	case r.global:
		return r.action
	case r.hasField:
		if r.typeName == typeName && r.fieldName == fieldName {
			return r.action
		}
	case r.typeName == typeName:
		return r.action
	}
	return typeFilterActionNext
}

type TypeFilterBuilder struct {
	rules []typeFilterRule
}

func NewTypeFilterBuilder() *TypeFilterBuilder {
	return (&TypeFilterBuilder{}).IncludeAll()
}

func NewTypeFilter() *TypeFilterBuilder {
	return NewTypeFilterBuilder()
}

func (b *TypeFilterBuilder) IncludeAll() *TypeFilterBuilder {
	b.rules = []typeFilterRule{{global: true, action: typeFilterActionInclude}}
	return b
}

func (b *TypeFilterBuilder) ExcludeAll() *TypeFilterBuilder {
	b.rules = []typeFilterRule{{global: true, action: typeFilterActionExclude}}
	return b
}

func (b *TypeFilterBuilder) Include(typeName string) *TypeFilterBuilder {
	requireTypeName(typeName)
	b.rules = append(b.rules, typeFilterRule{typeName: typeName, action: typeFilterActionInclude})
	return b
}

func (b *TypeFilterBuilder) IncludeRecursive(typeName string) *TypeFilterBuilder {
	requireTypeName(typeName)
	b.rules = append(b.rules, typeFilterRule{typeName: typeName, action: typeFilterActionIncludeRecursive})
	return b
}

func (b *TypeFilterBuilder) IncludeField(typeName, fieldName string) *TypeFilterBuilder {
	requireTypeName(typeName)
	requireFieldName(fieldName)
	b.rules = append(b.rules, typeFilterRule{typeName: typeName, fieldName: fieldName, hasField: true, action: typeFilterActionInclude})
	return b
}

func (b *TypeFilterBuilder) IncludeFieldRecursive(typeName, fieldName string) *TypeFilterBuilder {
	requireTypeName(typeName)
	requireFieldName(fieldName)
	b.rules = append(b.rules, typeFilterRule{typeName: typeName, fieldName: fieldName, hasField: true, action: typeFilterActionIncludeRecursive})
	return b
}

func (b *TypeFilterBuilder) Exclude(typeName string) *TypeFilterBuilder {
	requireTypeName(typeName)
	b.rules = append(b.rules, typeFilterRule{typeName: typeName, action: typeFilterActionExclude})
	return b
}

func (b *TypeFilterBuilder) ExcludeRecursive(typeName string) *TypeFilterBuilder {
	requireTypeName(typeName)
	b.rules = append(b.rules, typeFilterRule{typeName: typeName, action: typeFilterActionExcludeRecursive})
	return b
}

func (b *TypeFilterBuilder) ExcludeField(typeName, fieldName string) *TypeFilterBuilder {
	requireTypeName(typeName)
	requireFieldName(fieldName)
	b.rules = append(b.rules, typeFilterRule{typeName: typeName, fieldName: fieldName, hasField: true, action: typeFilterActionExclude})
	return b
}

func (b *TypeFilterBuilder) ExcludeFieldRecursive(typeName, fieldName string) *TypeFilterBuilder {
	requireTypeName(typeName)
	requireFieldName(fieldName)
	b.rules = append(b.rules, typeFilterRule{typeName: typeName, fieldName: fieldName, hasField: true, action: typeFilterActionExcludeRecursive})
	return b
}

func (b *TypeFilterBuilder) Build() Filter {
	return Filter{rules: append([]typeFilterRule(nil), b.rules...)}
}

func (b *TypeFilterBuilder) Resolve(schemas []schema.Schema) Filter {
	return b.Build().resolveWithSchemas(schemas)
}

func requireTypeName(typeName string) {
	if typeName == "" {
		panic("type name is required")
	}
}

func requireFieldName(fieldName string) {
	if fieldName == "" {
		panic("field name is required")
	}
}

type resolvedTypeFilter struct {
	typeActions  map[string]typeFilterAction
	fieldActions map[string]map[string]typeFilterAction
}

func (f resolvedTypeFilter) includesType(typeName string) bool {
	if action, ok := f.typeActions[typeName]; ok && action.included() {
		return true
	}
	for _, action := range f.fieldActions[typeName] {
		if action.included() {
			return true
		}
	}
	return false
}

func (f resolvedTypeFilter) includesField(typeName, fieldName string) bool {
	includedType := false
	if action, ok := f.typeActions[typeName]; ok {
		includedType = action.included()
	}
	includedField := false
	if fields := f.fieldActions[typeName]; fields != nil {
		if action, ok := fields[fieldName]; ok {
			includedField = action.included()
		}
	}
	return includedType || includedField
}

func (f *resolvedTypeFilter) setFieldAction(typeName, fieldName string, action typeFilterAction) {
	if action == typeFilterActionNext {
		return
	}
	fields := f.fieldActions[typeName]
	if fields == nil {
		fields = map[string]typeFilterAction{}
		f.fieldActions[typeName] = fields
	}
	fields[fieldName] = action
}

type resolvedVisitKey struct {
	typeName string
	action   typeFilterAction
}

type typeFilterRuleFn func(typeName, fieldName string) typeFilterAction

func resolveTypeFilter(rules []typeFilterRule, schemas []schema.Schema) resolvedTypeFilter {
	resolved := resolvedTypeFilter{
		typeActions:  map[string]typeFilterAction{},
		fieldActions: map[string]map[string]typeFilterAction{},
	}
	schemaByName := make(map[string]schema.Schema, len(schemas))
	for _, s := range schemas {
		schemaByName[s.Name] = s
	}
	for _, rule := range rules {
		ruleFn := rule.apply
		for _, s := range schemas {
			resolveTypeFilterRule(ruleFn, ruleFn(s.Name, ""), s.Name, schemaByName, &resolved, map[resolvedVisitKey]struct{}{})
		}
	}
	return resolved
}

func resolveTypeFilterRule(
	rule typeFilterRuleFn,
	action typeFilterAction,
	typeName string,
	schemaByName map[string]schema.Schema,
	resolved *resolvedTypeFilter,
	visited map[resolvedVisitKey]struct{},
) {
	key := resolvedVisitKey{typeName: typeName, action: action}
	if _, ok := visited[key]; ok {
		return
	}
	visited[key] = struct{}{}

	if action != typeFilterActionNext {
		resolved.typeActions[typeName] = action
	}

	s, ok := schemaByName[typeName]
	if !ok {
		return
	}

	switch s.Kind {
	case schema.ObjectKind:
		for _, field := range s.Fields {
			fieldAction := rule(typeName, field.Name)
			resolved.setFieldAction(typeName, field.Name, fieldAction)

			descendantAction := action
			if fieldAction.recursive() {
				descendantAction = fieldAction
			}
			if descendantAction.recursive() && field.Type == schema.Reference {
				nextAction := descendantAction
				resolveTypeFilterRule(
					func(string, string) typeFilterAction { return nextAction },
					nextAction,
					field.ReferencedType,
					schemaByName,
					resolved,
					visited,
				)
			}
		}
	case schema.ListKind, schema.SetKind:
		if action.recursive() {
			nextAction := action
			resolveTypeFilterRule(
				func(string, string) typeFilterAction { return nextAction },
				nextAction,
				s.Element,
				schemaByName,
				resolved,
				visited,
			)
		}
	case schema.MapKind:
		if action.recursive() {
			nextAction := action
			resolveTypeFilterRule(
				func(string, string) typeFilterAction { return nextAction },
				nextAction,
				s.Key,
				schemaByName,
				resolved,
				visited,
			)
			resolveTypeFilterRule(
				func(string, string) typeFilterAction { return nextAction },
				nextAction,
				s.Value,
				schemaByName,
				resolved,
				visited,
			)
		}
	}
}
