// SPDX-License-Identifier: Apache-2.0

package write_test

import (
	"math"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Person struct {
	ID   int64 `hollow:"id,key"`
	Name string
}

type Movie struct {
	ID       int64  `hollow:"id,key"`
	Title    string `hollow:"name,inline"`
	Rating   float32
	Score    float64
	Count    int
	Small    int16
	Flag     bool
	Blob     []byte
	Cast     []Person
	Tags     []string `hollow:"tags,set"`
	Awards   map[string]int64
	ByActor  map[Person]bool
	Director *Person
	Sequel   *Sequel
	Year     *int32 `hollow:"year,inline"`
	Ignored  string `hollow:"-"`
	private  int
}

type Sequel struct {
	ID    int64  `hollow:"id,key"`
	Title string `hollow:"name,inline"`
}

func TestStructSchemas(t *testing.T) {
	schemas, err := write.StructSchemas(Movie{})
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, s := range schemas {
		got = append(got, s.String())
	}
	want := []string{
		"String {\n\tstring value;\n}",
		"Person @PrimaryKey(id) {\n\tlong id;\n\tString name;\n}",
		"ListOfPerson List<Person>;",
		"SetOfString Set<String> @HashKey(value);",
		"Long {\n\tlong value;\n}",
		"MapOfStringToLong Map<String,Long> @HashKey(value);",
		"Boolean {\n\tboolean value;\n}",
		"MapOfPersonToBoolean Map<Person,Boolean> @HashKey(id);",
		"Sequel @PrimaryKey(id) {\n\tlong id;\n\tstring name;\n}",
	}
	if len(got) != 10 || !slices.Equal(got[:9], want) || !strings.HasPrefix(got[9], "Movie @PrimaryKey(id) {") {
		t.Fatalf("schemas\n%s", strings.Join(got, "\n"))
	}
	movie := schemas[9]
	var fields []string
	for _, f := range movie.Fields {
		fields = append(fields, f.Name+":"+string(f.Type)+":"+f.ReferencedType)
	}
	wantFields := []string{"id:LONG:", "name:STRING:", "rating:FLOAT:", "score:DOUBLE:", "count:LONG:", "small:INT:", "flag:BOOLEAN:",
		"blob:BYTES:", "cast:REFERENCE:ListOfPerson", "tags:REFERENCE:SetOfString", "awards:REFERENCE:MapOfStringToLong",
		"byActor:REFERENCE:MapOfPersonToBoolean", "director:REFERENCE:Person", "sequel:REFERENCE:Sequel", "year:INT:"}
	if !slices.Equal(fields, wantFields) {
		t.Fatalf("Movie fields\n%v\nwant\n%v", fields, wantFields)
	}
	if s, err := write.StructSchema(&Movie{}); err != nil || s.Name != "Movie" {
		t.Fatalf("StructSchema() = %v, %v", s.Name, err)
	}
}

func TestStructSchemaErrors(t *testing.T) {
	type Bad struct{ C chan int }
	type BadPtr struct{ P *[]int }
	type BadUintptr struct{ P uintptr }
	type BadArray struct{ A [3]int32 }
	type BadIface struct{ A any }
	for _, v := range []any{42, Bad{}, BadPtr{}, BadUintptr{}, BadArray{}, BadIface{}, struct{ A int }{}} {
		if _, err := write.StructSchemas(v); err == nil {
			t.Errorf("StructSchemas(%T) succeeded", v)
		}
	}
}

// Every Go integer kind maps to a Hollow field that holds all its values,
// or to an error when a value does not fit.
type Integers struct {
	I   int
	I8  int8
	I16 int16
	I32 int32
	I64 int64
	U   uint
	U8  uint8
	U16 uint16
	U32 uint32
	U64 uint64
}

func TestStructIntegerKinds(t *testing.T) {
	s, err := write.StructSchema(Integers{})
	if err != nil {
		t.Fatal(err)
	}
	want := "Integers {\n\tlong i;\n\tint i8;\n\tint i16;\n\tint i32;\n\tlong i64;\n\tlong u;\n\tint u8;\n\tint u16;\n\tlong u32;\n\tlong u64;\n}"
	if s.String() != want {
		t.Fatalf("schema\n%s\nwant\n%s", s, want)
	}
	extremes := []Integers{
		{I: 1<<40 + 5, I8: math.MinInt8, I16: math.MinInt16, I32: math.MinInt32 + 1, I64: math.MinInt64 + 1, U: math.MaxInt64, U8: math.MaxUint8, U16: math.MaxUint16, U32: math.MaxUint32, U64: math.MaxInt64},
		{I: math.MaxInt64, I8: math.MaxInt8, I16: math.MaxInt16, I32: math.MaxInt32, I64: math.MaxInt64},
	}
	e := write.New()
	var ordinals []int32
	for _, v := range extremes {
		o, err := write.AddStruct(e, v)
		if err != nil {
			t.Fatal(err)
		}
		ordinals = append(ordinals, o)
	}
	state := snapshot(t, e)
	ts, _ := state.Type("Integers")
	obj := ts.Object
	for n, v := range extremes {
		o := ordinals[n]
		longs := map[string]int64{"i": int64(v.I), "i64": v.I64, "u": int64(v.U), "u32": int64(v.U32), "u64": int64(v.U64)}
		for f, w := range longs {
			if got, ok := obj.ReadLong(o, f); !ok || got != w {
				t.Errorf("record %d: %s = %d, %v; want %d", n, f, got, ok, w)
			}
		}
		ints := map[string]int32{"i8": int32(v.I8), "i16": int32(v.I16), "i32": v.I32, "u8": int32(v.U8), "u16": int32(v.U16)}
		for f, w := range ints {
			if got, ok := obj.ReadInt(o, f); !ok || got != w {
				t.Errorf("record %d: %s = %d, %v; want %d", n, f, got, ok, w)
			}
		}
	}
	for _, bad := range []Integers{
		{U64: math.MaxInt64 + 1},
		{U: math.MaxUint64},
		{I32: math.MinInt32},
		{I64: math.MinInt64},
		{I: math.MinInt64},
	} {
		if _, err := write.AddStruct(write.New(), bad); err == nil {
			t.Errorf("AddStruct(%+v) succeeded", bad)
		}
	}
}

type conflictA struct {
	Left  sharedName
	Right otherShared
}

type sharedName struct{ X int32 }

type otherShared struct{ Y int64 }

func (otherShared) HollowTypeName() string { return "sharedName" }

type selfRef struct {
	Next *selfRef
}

type cycleA struct{ B cycleB }
type cycleB struct{ A []cycleA }

func TestStructSchemaConflictsAndCycles(t *testing.T) {
	_, err := write.StructSchemas(conflictA{})
	if err == nil || !strings.Contains(err.Error(), "write_test.sharedName") || !strings.Contains(err.Error(), "write_test.otherShared") {
		t.Errorf("conflicting names: %v", err)
	}
	// Across prototypes too.
	type one struct{ S sharedName }
	type two struct{ S otherShared }
	if _, err := write.StructSchemas(one{}, two{}); err == nil {
		t.Errorf("a name conflict across prototypes was accepted")
	}
	// The same schema under one name is not a conflict.
	type sameA struct{ X int32 }
	type sameB struct {
		A sameA
		B sharedName `hollow:"b,type=sameA"`
	}
	if _, err := write.StructSchemas(sameB{}); err != nil {
		t.Errorf("one schema shared under one name: %v", err)
	}
	_, err = write.StructSchemas(selfRef{})
	if err == nil || !strings.Contains(err.Error(), "write_test.selfRef.Next -> write_test.selfRef") {
		t.Errorf("self reference: %v", err)
	}
	_, err = write.StructSchemas(cycleA{})
	if err == nil || !strings.Contains(err.Error(), "circular") || !strings.Contains(err.Error(), "write_test.cycleB") {
		t.Errorf("indirect cycle: %v", err)
	}
}

func TestStructTagOptionsAreChecked(t *testing.T) {
	type Typo struct {
		ID int64 `hollow:"id,kye"`
	}
	type OldKey struct {
		M map[string]int32 `hollow:"m,key=K"`
	}
	type SetOnMap struct {
		M map[string]int32 `hollow:"m,set"`
	}
	type InlineStruct struct {
		P Person `hollow:"p,inline"`
	}
	type HashOnList struct {
		L []Person `hollow:"l,hash=id"`
	}
	type BadHashPath struct {
		S []Person `hollow:"s,set,hash=nope"`
	}
	type BadKeyPath struct {
		ID int64
	}
	type BadShards struct {
		P []Person `hollow:"p,shards=3"`
	}
	type ShardsOnStruct struct {
		P Person `hollow:"p,shards=2"`
	}
	type Twice struct {
		A int32 `hollow:"x"`
		B int32 `hollow:"x"`
	}
	type TypeOnInline struct {
		N int32 `hollow:"n,type=Count"`
	}
	for _, v := range []any{Typo{}, OldKey{}, SetOnMap{}, InlineStruct{}, HashOnList{}, BadHashPath{}, BadShards{}, ShardsOnStruct{}, Twice{}, TypeOnInline{}, badPrimaryKey{}} {
		if _, err := write.StructSchemas(v); err == nil {
			t.Errorf("StructSchemas(%T) succeeded", v)
		} else if _, ok := v.(Typo); ok && !strings.Contains(err.Error(), `"kye"`) {
			t.Errorf("typo error %v does not name the option", err)
		}
	}
}

type badPrimaryKey struct{ ID int64 }

func (badPrimaryKey) HollowPrimaryKey() []string { return []string{"missing"} }

type Genre string

func (Genre) HollowEnum() {}

type Country struct {
	Code string `hollow:"code,inline"`
}

type Release struct {
	Country Country `hollow:"country"`
	Year    int32   `hollow:"year"`
}

func (Release) HollowPrimaryKey() []string { return []string{"country.code", "year"} }
func (Release) HollowNumShards() int       { return 4 }

type Base struct {
	Created time.Time `hollow:"created"`
}

type Mapped struct {
	Base
	Title      string            `hollow:"title"`
	Inline     string            `hollow:"inline,inline"`
	MaybeInt   *int32            `hollow:"maybeInt"`
	InlineInt  *int32            `hollow:"inlineInt,inline"`
	RefInt     int32             `hollow:"refInt,reference"`
	Renamed    string            `hollow:"renamed,type=MovieTitle"`
	Genre      Genre             `hollow:"genre"`
	Genres     []Genre           `hollow:"genres,set"`
	Updated    *time.Time        `hollow:"updated"`
	Releases   []Release         `hollow:"releases,set,shards=2"`
	ByCountry  map[string]int32  `hollow:"byCountry,hash="`
	Explicit   []Release         `hollow:"explicit,set,type=ReleasesByYear,hash=year"`
	Named      map[string]string `hollow:"named,keytype=Region,valuetype=Label"`
	Elems      []int16           `hollow:"elems,elemtype=Small"`
	Characters []uint16
}

func TestStructMappingDefaultsAndOptions(t *testing.T) {
	schemas, err := write.StructSchemas(Mapped{})
	if err != nil {
		t.Fatal(err)
	}
	byName := map[string]string{}
	for _, s := range schemas {
		byName[s.Name] = s.String()
	}
	for name, want := range map[string]string{
		"Date":                 "Date {\n\tlong value;\n}",
		"Integer":              "Integer {\n\tint value;\n}",
		"MovieTitle":           "MovieTitle {\n\tstring value;\n}",
		"Genre":                "Genre {\n\tstring _name;\n}",
		"SetOfGenre":           "SetOfGenre Set<Genre> @HashKey(_name);",
		"Release":              "Release @PrimaryKey(country.code, year) {\n\tCountry country;\n\tint year;\n}",
		"SetOfRelease":         "SetOfRelease Set<Release> @HashKey(country.code, year);",
		"ReleasesByYear":       "ReleasesByYear Set<Release> @HashKey(year);",
		"MapOfStringToInteger": "MapOfStringToInteger Map<String,Integer>;",
		"MapOfStringToString":  "MapOfStringToString Map<Region,Label> @HashKey(value);",
		"ListOfShort":          "ListOfShort List<Small>;",
		"Small":                "Small {\n\tint value;\n}",
		"ListOfCharacter":      "ListOfCharacter List<Character>;",
		"Character":            "Character {\n\tint value;\n}",
		"Mapped": "Mapped {\n\tDate created;\n\tString title;\n\tstring inline;\n\tInteger maybeInt;\n\tint inlineInt;\n\tInteger refInt;\n" +
			"\tMovieTitle renamed;\n\tGenre genre;\n\tSetOfGenre genres;\n\tDate updated;\n\tSetOfRelease releases;\n" +
			"\tMapOfStringToInteger byCountry;\n\tReleasesByYear explicit;\n\tMapOfStringToString named;\n\tListOfShort elems;\n\tListOfCharacter characters;\n}",
	} {
		if got := byName[name]; got != want {
			t.Errorf("%s =\n%s\nwant\n%s", name, got, want)
		}
	}

	e := write.New()
	five := int32(5)
	created := time.UnixMilli(1700000000123)
	v := Mapped{
		Base: Base{Created: created}, Title: "t", Inline: "i", MaybeInt: &five, RefInt: 7, Renamed: "r", Genre: "drama",
		Genres: []Genre{"drama", "comedy"}, Releases: []Release{{Country{"US"}, 2001}}, Elems: []int16{-3},
	}
	o, err := write.AddStruct(e, v)
	if err != nil {
		t.Fatal(err)
	}
	if n := e.NumShards("Release"); n != 4 {
		t.Errorf("Release has %d shards, want 4 (HollowNumShards)", n)
	}
	if n := e.NumShards("SetOfRelease"); n != 2 {
		t.Errorf("SetOfRelease has %d shards, want 2 (shards=2)", n)
	}
	state := snapshot(t, e)
	mt, _ := state.Type("Mapped")
	read := func(field, typ string) int32 {
		ref, ok := mt.Object.ReadOrdinal(o, field)
		if !ok {
			t.Fatalf("%s is null", field)
		}
		return ref
	}
	dates, _ := state.Type("Date")
	if ms, _ := dates.Object.ReadLong(read("created", "Date"), "value"); ms != created.UnixMilli() {
		t.Errorf("created = %d, want %d", ms, created.UnixMilli())
	}
	if !mt.Object.IsNull(o, mt.Object.FieldIndex("updated")) || !mt.Object.IsNull(o, mt.Object.FieldIndex("inlineInt")) {
		t.Errorf("nil pointers are not null")
	}
	ints, _ := state.Type("Integer")
	if x, _ := ints.Object.ReadInt(read("maybeInt", "Integer"), "value"); x != 5 {
		t.Errorf("maybeInt = %d", x)
	}
	genres, _ := state.Type("Genre")
	if g, _ := genres.Object.ReadString(read("genre", "Genre"), "_name"); g != "drama" {
		t.Errorf("genre = %q", g)
	}
	e = write.New()
	if _, err := write.AddStruct(e, Mapped{Base: Base{Created: created.Add(time.Microsecond)}}); err == nil {
		t.Errorf("a sub-millisecond time was accepted")
	}
	if _, err := write.AddStruct(e, Mapped{Genres: []Genre{"x"}, Releases: []Release{{}}, Elems: []int16{1}, Named: map[string]string{"a": "b"}}); err != nil {
		t.Errorf("AddStruct() error = %v", err)
	}
}

func TestAddStruct(t *testing.T) {
	e := write.New()
	alice := Person{ID: 1, Name: "Alice"}
	sequel := &Sequel{ID: 2, Title: "Two"}
	m := Movie{
		ID: 1, Title: "One", Rating: 4.5, Score: 9.25, Count: 3, Small: -2, Flag: true, Blob: []byte{9},
		Cast: []Person{alice, {ID: 2, Name: "Bob"}}, Tags: []string{"b", "a"},
		Awards: map[string]int64{"gold": 1, "silver": 2}, ByActor: map[Person]bool{alice: true},
		Director: &alice, Sequel: sequel, Ignored: "x",
	}
	o, err := write.AddStruct(e, m)
	if err != nil {
		t.Fatal(err)
	}
	again, err := write.AddStruct(e, &m)
	if err != nil || again != o {
		t.Fatalf("the same struct again = %d, %v; want %d", again, err, o)
	}
	if _, err := write.AddStruct(e, Movie{ID: 3}); err != nil {
		t.Fatal(err)
	}
	state := snapshot(t, e)
	movies, _ := state.Type("Movie")
	mo := movies.Object
	if mo.PopulatedCount() != 2 {
		t.Fatalf("%d movies, want 2", mo.PopulatedCount())
	}
	if v, _ := mo.ReadString(o, "name"); v != "One" {
		t.Fatalf("name = %q", v)
	}
	if v, _ := mo.ReadInt(o, "small"); v != -2 {
		t.Fatalf("small = %d", v)
	}
	if !mo.IsNull(o, mo.FieldIndex("year")) {
		t.Fatalf("nil *int32 not null")
	}
	seq, _ := mo.ReadOrdinal(o, "sequel")
	sequels, _ := state.Type("Sequel")
	if v, _ := sequels.Object.ReadString(seq, "name"); v != "Two" {
		t.Fatalf("sequel name = %q", v)
	}
	people, _ := state.Type("Person")
	if people.Object.PopulatedCount() != 2 {
		t.Fatalf("%d people; Alice is shared and stored once", people.Object.PopulatedCount())
	}
	strs, _ := state.Type("String")
	if strs.Object.PopulatedCount() != 6 {
		t.Fatalf("%d strings, want 6 (Alice, Bob, a, b, gold, silver), each once", strs.Object.PopulatedCount())
	}
	dir, _ := mo.ReadOrdinal(o, "director")
	castRef, _ := mo.ReadOrdinal(o, "cast")
	lists, _ := state.Type("ListOfPerson")
	if cast := lists.List.Elements(castRef); len(cast) != 2 || cast[0] != dir {
		t.Fatalf("cast %v, director %d", cast, dir)
	}
	awards, _ := state.Type("MapOfStringToLong")
	awardsRef, _ := mo.ReadOrdinal(o, "awards")
	if awards.Map.Size(awardsRef) != 2 {
		t.Fatalf("awards size %d", awards.Map.Size(awardsRef))
	}
}

func TestFlatRecordFromStruct(t *testing.T) {
	e := write.New()
	m := Movie{ID: 7, Title: "Seven", Cast: []Person{{ID: 1, Name: "A"}}}
	f, err := write.FlatRecordFromStruct(e, m)
	if err != nil {
		t.Fatal(err)
	}
	if f.Type() != "Movie" || f.NumRecords() != 4 { // Movie, ListOfPerson, Person, String
		t.Fatalf("flat record of %s with %d records", f.Type(), f.NumRecords())
	}
	viaFlat, err := e.AddFlatRecord(f)
	if err != nil {
		t.Fatal(err)
	}
	direct, err := write.AddStruct(e, m)
	if err != nil || direct != viaFlat {
		t.Fatalf("AddStruct = %d, %v; AddFlatRecord = %d", direct, err, viaFlat)
	}
	if _, ok := f.Schemas()["ListOfPerson"]; !ok {
		t.Fatalf("flat record schemas %v", f.Schemas())
	}
}

func TestFlatRecordWriterValidates(t *testing.T) {
	e := write.New()
	for _, s := range []schema.Schema{
		must(schema.Object("String", []schema.Field{{Name: "value", Type: schema.String}})),
		must(schema.Object("Movie", []schema.Field{{Name: "id", Type: schema.Long}, {Name: "title", Type: schema.Reference, ReferencedType: "String"}}, "id")),
		must(schema.List("ListOfString", "String")),
	} {
		if err := e.AddType(s); err != nil {
			t.Fatal(err)
		}
	}
	w := write.NewFlatRecordWriter(e)
	if _, err := w.Generate(); err == nil {
		t.Fatalf("an empty flat record was generated")
	}
	movie, _ := w.NewObjectRecord("Movie")
	movie.SetLong("id", 1)
	movie.SetReference("title", 0)
	if _, err := w.AddObject(movie); err == nil {
		t.Fatalf("a reference to a record not added was accepted")
	}
	str, _ := w.NewObjectRecord("String")
	str.SetString("value", "x")
	s0, err := w.AddObject(str)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := w.AddList("ListOfString", []write.Ref{write.Ref(s0)}); err != nil {
		t.Fatal(err)
	}
	movie.Reset()
	movie.SetLong("id", 1)
	movie.SetReference("title", 1) // the list, not a String
	if _, err := w.AddObject(movie); err == nil {
		t.Fatalf("a reference to a record of the wrong type was accepted")
	}
	if _, err := w.NewObjectRecord("ListOfString"); err == nil {
		t.Fatalf("NewObjectRecord accepted a list type")
	}
	if _, err := w.AddSet("ListOfString", nil); err == nil {
		t.Fatalf("AddSet accepted a list type")
	}
	movie.Reset()
	movie.SetLong("id", 1)
	movie.SetReference("title", s0)
	if top, err := w.AddObject(movie); err != nil || top != 2 {
		t.Fatalf("AddObject() = %d, %v", top, err)
	}
	f, err := w.Generate()
	if err != nil {
		t.Fatal(err)
	}
	w.Reset()
	if f.Type() != "Movie" || f.NumRecords() != 3 {
		t.Fatalf("flat record %s/%d after the writer was reset", f.Type(), f.NumRecords())
	}
	o, err := e.AddFlatRecord(f)
	if err != nil {
		t.Fatal(err)
	}
	state := snapshot(t, e)
	mt, _ := state.Type("Movie")
	ref, _ := mt.Object.ReadOrdinal(o, "title")
	st, _ := state.Type("String")
	if v, _ := st.Object.ReadString(ref, "value"); v != "x" {
		t.Fatalf("title = %q", v)
	}
}

type Award struct {
	Name string
}

func (Award) HollowTypeName() string { return "Prize" }

type Catalog struct {
	ID      int64            `hollow:"id,key"`
	Ids     []int64          `hollow:"ids,elemtype=MovieId"`
	Tags    []string         `hollow:"tags,set,type=CatalogTags,elemtype=TagString"`
	Labels  map[string]int32 `hollow:"labels,keytype=LabelKey"`
	Award   Award
	Renamed Award `hollow:"renamed,type=OtherAward"`
}

func TestStructNamingOptions(t *testing.T) {
	schemas, err := write.StructSchemas(Catalog{})
	if err != nil {
		t.Fatal(err)
	}
	byName := map[string]schema.Schema{}
	for _, s := range schemas {
		byName[s.Name] = s
	}
	checks := []struct{ name, want string }{
		{"ListOfLong", "ListOfLong List<MovieId>;"},
		{"MovieId", "MovieId {\n\tlong value;\n}"},
		{"CatalogTags", "CatalogTags Set<TagString> @HashKey(value);"},
		{"MapOfStringToInteger", "MapOfStringToInteger Map<LabelKey,Integer> @HashKey(value);"},
		{"Prize", "Prize {\n\tString name;\n}"},
		{"OtherAward", "OtherAward {\n\tString name;\n}"},
	}
	for _, c := range checks {
		if got := byName[c.name].String(); got != c.want {
			t.Errorf("%s = %q, want %q", c.name, got, c.want)
		}
	}
	e := write.New()
	if _, err := write.AddStruct(e, Catalog{ID: 1, Ids: []int64{5}, Tags: []string{"x"}, Labels: map[string]int32{"a": 1}, Renamed: Award{Name: "r"}}); err != nil {
		t.Fatal(err)
	}
	state := snapshot(t, e)
	for _, name := range []string{"MovieId", "TagString", "LabelKey", "OtherAward"} {
		if ts, ok := state.Type(name); !ok || ts.Object.PopulatedCount() != 1 {
			t.Errorf("type %s missing or not populated", name)
		}
	}
	type BadOption struct {
		N int `hollow:"n,elemtype=X"`
	}
	if _, err := write.StructSchemas(BadOption{}); err == nil {
		t.Errorf("a naming option on a scalar field was accepted")
	}
}
