// SPDX-License-Identifier: Apache-2.0

package codegen

import (
	"bytes"
	"math/rand/v2"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

func must[T any](v T, err error) T {
	if err != nil {
		panic(err)
	}
	return v
}

func obj(name string, pk []string, fields ...schema.Field) schema.Schema {
	return must(schema.Object(name, fields, pk...))
}

func fld(name string, t schema.FieldType) schema.Field { return schema.Field{Name: name, Type: t} }

func ref(name, target string) schema.Field {
	return schema.Field{Name: name, Type: schema.Reference, ReferencedType: target}
}

// movieSchemas is the data model of internal/movieapi.
func movieSchemas(t *testing.T) []schema.Schema {
	t.Helper()
	text, err := os.ReadFile(filepath.Join("internal", "movieapi", "movie.hollow"))
	if err != nil {
		t.Fatal(err)
	}
	return must(schema.ParseAll(string(text)))
}

// TestGeneratedPackageUpToDate keeps internal/movieapi, which the runtime
// tests and benchmarks use, in step with the generator.
func TestGeneratedPackageUpToDate(t *testing.T) {
	got, err := Generate(movieSchemas(t), Config{Package: "movieapi", APIName: "MovieAPI", License: "Apache-2.0"})
	if err != nil {
		t.Fatal(err)
	}
	want, err := os.ReadFile(filepath.Join("internal", "movieapi", "movieapi.go"))
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatal("internal/movieapi/movieapi.go is stale: run go generate ./codegen/internal/movieapi")
	}
}

func TestGenerateIsDeterministic(t *testing.T) {
	schemas := movieSchemas(t)
	first, err := Generate(schemas, Config{Package: "p"})
	if err != nil {
		t.Fatal(err)
	}
	r := rand.New(rand.NewPCG(1, 2))
	for range 5 {
		r.Shuffle(len(schemas), func(i, j int) { schemas[i], schemas[j] = schemas[j], schemas[i] })
		again, err := Generate(schemas, Config{Package: "p"})
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(first, again) {
			t.Fatal("output depends on the order of the schemas")
		}
	}
}

func TestGeneratedShape(t *testing.T) {
	out := string(must(Generate(movieSchemas(t), Config{Package: "movieapi", APIName: "MovieAPI", License: "Apache-2.0"})))
	for _, want := range []string{
		"type MovieAPI struct",
		"func NewMovieAPI(engine read.Engine) *MovieAPI",
		"func BindMovieAPI(c *consumer.Consumer) *api.Binding[*MovieAPI]",
		"func (a *MovieAPI) Movie(ordinal int32) Movie",
		"func (a *MovieAPI) AllMovie() iter.Seq[Movie]",
		"func (a *MovieAPI) MovieTypeAPI() *MovieTypeAPI",
		"func (r Movie) ID() (int64, bool)",
		"func (r Movie) Title() (String, bool)",
		"func (r Movie) TitleAsString() (string, bool)",
		"func (r Movie) Poster() ([]byte, bool)",
		"func (r Movie) IsTaglineEqual(value string) bool",
		"func (r Movie) Cast() (ListOfActor, bool)",
		"func (l ListOfActor) Get(i int) Actor",
		"func (l ListOfActor) All() iter.Seq2[int, Actor]",
		"func (s SetOfTag) Find(name string) (Tag, bool)",
		"func (s SetOfActor) Contains(element Actor) bool",
		"func (m MapOfStringToAward) All() iter.Seq2[String, Award]",
		"func (m MapOfStringToAward) Get(key String) (Award, bool)",
		"func (m MapOfStringToAward) FindValue(value string) (Award, bool)",
		"func (m MapOfStringToAward) FindEntry(value string) (String, Award, bool)",
		"func NewMoviePrimaryKeyIndex(b *api.Binding[*MovieAPI]) (*MoviePrimaryKeyIndex, error)",
		"func (i *MoviePrimaryKeyIndex) Find(id int64) (Movie, bool)",
		"func NewMovieUniqueKeyIndex(b *api.Binding[*MovieAPI], fields ...string) (*api.UniqueKeyIndex[*MovieAPI, Movie], error)",
		"func NewMovieHashIndex(b *api.Binding[*MovieAPI], matchPaths ...string) (*api.HashIndex[*MovieAPI, Movie], error)",
	} {
		if !strings.Contains(out, want) {
			t.Errorf("generated source lacks %q", want)
		}
	}
	if t.Failed() {
		t.Log(out)
	}
}

func TestGetterOptions(t *testing.T) {
	schemas := []schema.Schema{obj("Movie", nil, fld("id", schema.Long), fld("adult", schema.Boolean), fld("isNew", schema.Boolean))}
	prefixed := string(must(Generate(schemas, Config{Package: "p", GetterPrefix: "get"})))
	for _, want := range []string{"func (r Movie) GetID() (int64, bool)", "func (r Movie) GetAdult() (bool, bool)"} {
		if !strings.Contains(prefixed, want) {
			t.Errorf("getter prefix: lacks %q", want)
		}
	}
	is := string(must(Generate(schemas, Config{Package: "p", BooleanIsPrefix: true})))
	for _, want := range []string{"func (r Movie) ID() (int64, bool)", "func (r Movie) IsAdult() (bool, bool)", "func (r Movie) IsNew() (bool, bool)"} {
		if !strings.Contains(is, want) {
			t.Errorf("boolean is prefix: lacks %q", want)
		}
	}
	named := string(must(Generate(schemas, Config{Package: "p", APIName: "movie_dataset"})))
	if !strings.Contains(named, "type MovieDataset struct") || !strings.Contains(named, "func BindMovieDataset(") {
		t.Error("API name is not export-cased")
	}
}

// collisionSchemas is a data model whose names collide with Go keywords and
// predeclared identifiers, with each other after export-casing, and with the
// generated types' own identifiers.
func collisionSchemas() []schema.Schema {
	return []schema.Schema{
		obj("movie", []string{"type"}, fld("type", schema.Long), fld("func", schema.String), fld("range", schema.Int)),
		obj("Movie", nil,
			fld("ordinal", schema.Int), fld("API", schema.Long), fld("typeAPI", schema.Boolean),
			fld("a_b", schema.Float), fld("aB", schema.Double), fld("1st", schema.Bytes), fld("_x", schema.String),
			fld("émile", schema.Int), fld("string", schema.String), fld("isStringEqual", schema.Boolean),
			ref("title", "String"), ref("titleAsString", "Missing"), ref("nested", "ListOfListOfMovie"),
			ref("tags", "SetOfTag"), ref("byName", "MapByName"), ref("unknownSet", "SetOfMissing"), ref("loose", "MapLoose")),
		obj("Engine", nil, fld("x", schema.Int)),
		obj("HollowAPI", nil, fld("y", schema.Int)),
		obj("MovieTypeAPI", nil, fld("z", schema.Int)),
		obj("type", nil),
		obj("String", nil, fld("value", schema.String)),
		obj("Tag", nil, fld("s", schema.String), fld("k", schema.Int), ref("e", "String"), fld("type", schema.Long), ref("owner", "movie")),
		must(schema.List("ListOfMovie", "Movie")),
		must(schema.List("ListOfListOfMovie", "ListOfMovie")),
		must(schema.Set("SetOfTag", "Tag", "s", "k", "e", "type", "owner!")),
		must(schema.Set("SetOfMissing", "Missing", "id")),
		must(schema.Map("MapByName", "String", "Tag", "value")),
		must(schema.Map("MapLoose", "Missing", "movie", "nope")),
	}
}

// keySchemas is a data model with a primary key of every shape the
// generator gives a typed Find: one field of each scalar type, a reference
// expanded into its single field, a reference ordinal ("!"), and a
// composite key; and sets and maps hash-keyed by several of them.
func keySchemas() []schema.Schema {
	return []schema.Schema{
		obj("KInt", []string{"k"}, fld("k", schema.Int)),
		obj("KLong", []string{"k"}, fld("k", schema.Long)),
		obj("KBool", []string{"k"}, fld("k", schema.Boolean)),
		obj("KFloat", []string{"k"}, fld("k", schema.Float), fld("v", schema.Int)),
		obj("KDouble", []string{"k"}, fld("k", schema.Double)),
		obj("KString", []string{"k"}, fld("k", schema.String)),
		obj("KBytes", []string{"k"}, fld("k", schema.Bytes), fld("v", schema.Int)),
		obj("String", nil, fld("value", schema.String)),
		obj("Box", nil, fld("a", schema.Int), fld("b", schema.Int)),
		obj("KName", []string{"name"}, ref("name", "String")),
		obj("KBox", []string{"box!"}, ref("box", "Box")),
		obj("KComp", []string{"i", "name", "d", "b"}, fld("i", schema.Int), ref("name", "String"), fld("d", schema.Double), fld("b", schema.Boolean)),
		must(schema.Set("SetOfKComp", "KComp", "i", "name", "d", "b")),
		must(schema.Set("SetOfKBox", "KBox", "box!")),
		must(schema.Map("MapOfKFloatToKBytes", "KFloat", "KBytes", "k")),
		must(schema.Map("MapOfKBytesToKBool", "KBytes", "KBool", "k")),
	}
}

func TestCollidingNamesArePredictable(t *testing.T) {
	n, err := NamesOf(collisionSchemas(), Config{Package: "p"})
	if err != nil {
		t.Fatal(err)
	}
	byName := map[string]TypeNames{}
	for _, tn := range n.Types {
		byName[tn.Schema.Name] = tn
	}
	check := func(what, got, want string) {
		t.Helper()
		if got != want {
			t.Errorf("%s = %q, want %q", what, got, want)
		}
	}
	check("API", n.API, "HollowAPI")
	check("handle of HollowAPI", byName["HollowAPI"].Handle, "HollowAPI_")
	check("handle of Movie", byName["Movie"].Handle, "Movie")
	check("handle of movie", byName["movie"].Handle, "Movie_")
	check("handle of type", byName["type"].Handle, "Type")
	check("handle of MovieTypeAPI", byName["MovieTypeAPI"].Handle, "MovieTypeAPI")
	check("type API of Movie", byName["Movie"].TypeAPI, "MovieTypeAPI_")
	check("API method of Engine", byName["Engine"].Get, "Engine_")
	getters := byName["Movie"].Getters
	for i, want := range []string{"Ordinal_", "API_", "TypeAPI_", "AB", "AB_", "X1st", "X", "Émile", "String", "IsStringEqual"} {
		check("getter of Movie."+byName["Movie"].Schema.Fields[i].Name, getters[i], want)
	}
	check("equality method of Movie.string", byName["Movie"].equals[8], "IsStringEqual_")
}

// TestGeneratedCodeCompiles builds and vets generated code for data models
// with colliding names, missing types and unresolvable keys, getter options,
// and every shape of primary key and hash key.
func TestGeneratedCodeCompiles(t *testing.T) {
	if testing.Short() {
		t.Skip("builds code with the go tool")
	}
	goTool, err := exec.LookPath("go")
	if err != nil {
		t.Skip("go tool not on PATH")
	}
	_, file, _, _ := runtime.Caller(0)
	moduleDir := filepath.Dir(filepath.Dir(file))
	dir := t.TempDir()
	write := func(name string, data []byte) {
		t.Helper()
		path := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, data, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	goLine := "go 1.23.0"
	if mod, err := os.ReadFile(filepath.Join(moduleDir, "go.mod")); err == nil {
		for _, line := range strings.Split(string(mod), "\n") {
			if strings.HasPrefix(line, "go ") {
				goLine = strings.TrimSpace(line)
			}
		}
	}
	write("go.mod", []byte("module gentest\n\n"+goLine+"\n\nrequire github.com/shadow-technologies/hollow-native/go v0.0.0\n\nreplace github.com/shadow-technologies/hollow-native/go => "+moduleDir+"\n"))
	gen := func(pkg string, src []byte, err error) {
		t.Helper()
		if err != nil {
			t.Fatalf("%s: %v", pkg, err)
		}
		write(filepath.Join(pkg, "api.go"), src)
	}
	collisions := collisionSchemas()
	src, err := Generate(collisions, Config{Package: "collisions"})
	gen("collisions", src, err)
	src, err = Generate(collisions, Config{Package: "prefixed", GetterPrefix: "Get", APIName: "type"})
	gen("prefixed", src, err)
	src, err = Generate(collisions, Config{Package: "boolis", BooleanIsPrefix: true})
	gen("boolis", src, err)
	src, err = Generate(nil, Config{Package: "empty"})
	gen("empty", src, err)
	src, err = Generate(movieSchemas(t), Config{Package: "movies", APIName: "Movies", GetterPrefix: "get", BooleanIsPrefix: true})
	gen("movies", src, err)
	src, err = Generate(movieSchemas(t)[:1], Config{Package: "single"})
	gen("single", src, err)
	src, err = Generate(keySchemas(), Config{Package: "keys"})
	gen("keys", src, err)

	// Use what the collisions produced, so that a wrong name fails to build.
	write("use/use.go", []byte(`package use

import (
	"github.com/shadow-technologies/hollow-native/go/read"
	"gentest/collisions"
)

func Use(e read.Engine) (n int) {
	a := collisions.NewHollowAPI(e)
	for m := range a.AllMovie() {
		m.Ordinal_()
		m.AB()
		m.AB_()
		m.Émile()
		if tags, ok := m.Tags(); ok {
			owner, _ := tags.Find("x", 1, "y", 2, a.Movie_(0))
			_ = owner
			for tag := range tags.All() {
				tags.Contains(tag)
			}
		}
		if nested, ok := m.Nested(); ok {
			for _, l := range nested.All() {
				n += l.Len()
			}
		}
		if loose, ok := m.Loose(); ok {
			for k, v := range loose.All() {
				n += int(k)
				_, _ = loose.Get(k)
				_ = v
			}
		}
		if u, ok := m.UnknownSet(); ok {
			u.Contains(int32(3))
		}
		o, _ := m.TitleAsString()
		_ = o
		s, _ := m.TitleAsString_()
		_ = s
	}
	for x := range a.AllType() {
		n += int(x.Ordinal())
	}
	_ = a.Engine_(0)
	return n
}
`))
	write("use/keys.go", []byte(`package use

import (
	"github.com/shadow-technologies/hollow-native/go/api"
	"gentest/keys"
)

func UseKeys(b *api.Binding[*keys.HollowAPI]) {
	a := b.Current()
	if i, err := keys.NewKIntPrimaryKeyIndex(b); err == nil {
		i.Find(int32(1))
	}
	if i, err := keys.NewKLongPrimaryKeyIndex(b); err == nil {
		i.Find(int64(1))
	}
	if i, err := keys.NewKBoolPrimaryKeyIndex(b); err == nil {
		i.Find(true)
	}
	if i, err := keys.NewKFloatPrimaryKeyIndex(b); err == nil {
		i.Find(float32(1))
	}
	if i, err := keys.NewKDoublePrimaryKeyIndex(b); err == nil {
		i.Find(1.5)
	}
	if i, err := keys.NewKStringPrimaryKeyIndex(b); err == nil {
		i.Find("x")
	}
	if i, err := keys.NewKBytesPrimaryKeyIndex(b); err == nil {
		i.Find([]byte{1})
	}
	if i, err := keys.NewKNamePrimaryKeyIndex(b); err == nil {
		i.Find("x")
	}
	if i, err := keys.NewKBoxPrimaryKeyIndex(b); err == nil {
		i.Find(a.Box(0))
	}
	if i, err := keys.NewKCompPrimaryKeyIndex(b); err == nil {
		i.Find(int32(1), "x", 2.5, true)
	}
	for s := range a.AllSetOfKComp() {
		s.Find(int32(1), "x", 2.5, true)
	}
	for s := range a.AllSetOfKBox() {
		s.Find(a.Box(0))
	}
	for m := range a.AllMapOfKFloatToKBytes() {
		m.FindEntry(float32(1))
		m.FindKey(float32(1))
		m.FindValue(float32(1))
	}
	for m := range a.AllMapOfKBytesToKBool() {
		m.FindEntry([]byte{1})
	}
}
`))
	for _, args := range [][]string{{"build", "./..."}, {"vet", "./..."}} {
		cmd := exec.Command(goTool, args...)
		cmd.Dir = dir
		cmd.Env = append(os.Environ(), "GOWORK=off", "GOFLAGS=-mod=mod")
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("go %s: %v\n%s", strings.Join(args, " "), err, out)
		}
	}
	gofmt := exec.Command(filepath.Join(filepath.Dir(goTool), "gofmt"), "-l", "collisions", "prefixed", "boolis", "empty", "movies", "single", "keys")
	gofmt.Dir = dir
	if out, err := gofmt.CombinedOutput(); err != nil || len(bytes.TrimSpace(out)) > 0 {
		t.Fatalf("gofmt -l: %v\n%s", err, out)
	}
}

func TestGenerateLicenseHeader(t *testing.T) {
	schemas := movieSchemas(t)
	plain, err := Generate(schemas, Config{Package: "p"})
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.HasPrefix(plain, []byte("// Code generated by hollow-codegen. DO NOT EDIT.\n")) {
		t.Errorf("without a license the file should start with the generated-code line, got %q", plain[:60])
	}
	licensed, err := Generate(schemas, Config{Package: "p", License: "Apache-2.0 OR MIT"})
	if err != nil {
		t.Fatal(err)
	}
	if want := "// SPDX-License-Identifier: Apache-2.0 OR MIT\n\n// Code generated by hollow-codegen. DO NOT EDIT.\n"; !bytes.HasPrefix(licensed, []byte(want)) {
		t.Errorf("licensed file starts %q, want %q", licensed[:80], want)
	}
	for _, bad := range []string{"MIT\npackage evil", "MIT */", "MIT // x"} {
		if _, err := Generate(schemas, Config{Package: "p", License: bad}); err == nil {
			t.Errorf("License %q accepted", bad)
		}
	}
}
