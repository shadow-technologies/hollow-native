package hollowtest

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
)

type Manifest struct {
	Generator string    `json:"generator"`
	Fixtures  []Fixture `json:"fixtures"`
	root      string
}

type Fixture struct {
	Type    string `json:"type"`
	Name    string `json:"name,omitempty"`
	Version int64  `json:"version,omitempty"`
	From    int64  `json:"from,omitempty"`
	To      int64  `json:"to,omitempty"`
	File    string `json:"file"`
}

func LoadManifest(path string) (Manifest, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return Manifest{}, err
	}
	var manifest Manifest
	if err := json.Unmarshal(data, &manifest); err != nil {
		return Manifest{}, err
	}
	manifest.root = filepath.Dir(path)
	return manifest, nil
}

func (m Manifest) Path(f Fixture) string {
	return filepath.Join(m.root, f.File)
}

func (m Manifest) FixturesByType(kind string) []Fixture {
	var out []Fixture
	for _, f := range m.Fixtures {
		if f.Type == kind {
			out = append(out, f)
		}
	}
	return out
}

func (m Manifest) Find(kind, name string) (Fixture, bool) {
	for _, f := range m.Fixtures {
		if f.Type == kind && f.Name == name {
			return f, true
		}
	}
	return Fixture{}, false
}

func (m Manifest) MustFind(kind, name string) (Fixture, error) {
	f, ok := m.Find(kind, name)
	if !ok {
		return Fixture{}, fmt.Errorf("fixture %s/%s not found", kind, name)
	}
	return f, nil
}
