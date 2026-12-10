// SPDX-License-Identifier: Apache-2.0

package main

import (
	"fmt"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/internal/structmap"
	"github.com/shadow-technologies/hollow-native/go/schema"
)

// schemasFromGoSource derives the schemas of Go structs declared in a
// source file with the struct mapping of write.StructSchemas (the same
// implementation, reading the types from source instead of through
// reflection). goTypesCSV selects the structs; by default every struct the
// file declares is mapped.
func schemasFromGoSource(path, goTypesCSV string) ([]schema.Schema, error) {
	if strings.TrimSpace(path) == "" {
		return nil, fmt.Errorf("--go-source path is required")
	}
	pkg, err := structmap.LoadSource(path)
	if err != nil {
		return nil, err
	}
	names := parseTypeNames(goTypesCSV)
	if len(names) == 0 {
		names = pkg.StructNames()
		if len(names) == 0 {
			return nil, fmt.Errorf("no struct type declarations found in %s", path)
		}
	}
	b := structmap.NewBuilder()
	for _, name := range names {
		t, ok := pkg.Type(name)
		if !ok {
			return nil, fmt.Errorf("type %s is not declared in the package of %s", name, path)
		}
		if _, err := b.Add(t); err != nil {
			return nil, err
		}
	}
	return b.Schemas(), nil
}

func parseTypeNames(csv string) []string {
	var names []string
	seen := map[string]bool{}
	for _, part := range strings.Split(csv, ",") {
		if name := strings.TrimSpace(part); name != "" && !seen[name] {
			seen[name] = true
			names = append(names, name)
		}
	}
	return names
}
