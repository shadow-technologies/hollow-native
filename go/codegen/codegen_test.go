package codegen

import (
	"strings"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/schema"
)

func TestGenerateObjectAccessor(t *testing.T) {
	s := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "rating", Type: schema.Int},
		{Name: "poster", Type: schema.Bytes},
		{Name: "title", Type: schema.Reference, ReferencedType: "String"},
	}, "id"))
	out, err := GenerateObjectAccessor("movieapi", s)
	if err != nil {
		t.Fatalf("GenerateObjectAccessor() error = %v", err)
	}
	text := string(out)
	for _, want := range []string{
		"package movieapi",
		"type Movie struct",
		"func NewMovie(engine read.Engine, ordinal int32) (Movie, bool)",
		"func (r Movie) Ordinal() int32",
		"func (r Movie) Valid() bool",
		"func (r Movie) Id() (int64, bool)",
		"func (r Movie) Rating() (int32, bool)",
		"func (r Movie) Poster() ([]byte, bool)",
		"func (r Movie) TitleOrdinal() (int32, bool)",
	} {
		if !strings.Contains(text, want) {
			t.Fatalf("generated source missing %q:\n%s", want, text)
		}
	}
}

func TestGenerateAccessorsIncludesTypedHelpersAndFacade(t *testing.T) {
	actorSchema := must(schema.Object("Actor", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.String},
		{Name: "lead", Type: schema.Reference, ReferencedType: "Actor"},
		{Name: "poster", Type: schema.Bytes},
	}, "id"))
	listSchema := must(schema.List("ActorList", "Actor"))
	setSchema := must(schema.Set("ActorSet", "Actor"))
	mapSchema := must(schema.Map("ActorMap", "Actor", "Actor"))
	out, err := GenerateAccessors("movieapi", []schema.Schema{actorSchema, movieSchema, listSchema, setSchema, mapSchema})
	if err != nil {
		t.Fatalf("GenerateAccessors() error = %v", err)
	}
	text := string(out)
	for _, want := range []string{
		"type HollowAPI struct",
		"func NewHollowAPI(engine read.Engine) HollowAPI",
		"const MovieHollowTypeName = \"Movie\"",
		"func (a HollowAPI) Movie(ordinal int32) (Movie, bool)",
		"type MovieTypeAPI struct",
		"func NewMovieTypeAPI(engine read.Engine) (MovieTypeAPI, bool)",
		"func (a HollowAPI) MovieTypeAPI() (MovieTypeAPI, bool)",
		"type MovieDataAccessor struct",
		"func NewMovieDataAccessor(api HollowAPI) MovieDataAccessor",
		"func (a HollowAPI) MovieDataAccessor() MovieDataAccessor",
		"func (d MovieDataAccessor) TypeAPI() (MovieTypeAPI, bool)",
		"func (d MovieDataAccessor) FieldIndex(fields ...string) (*index.FieldIndex, error)",
		"func (d MovieDataAccessor) UniqueKeyIndex(fields ...string) (*index.UniqueKey, error)",
		"func (d MovieDataAccessor) FindOrdinalsByField(fields []string, values ...any) []int32",
		"func (d MovieDataAccessor) FindMatchesByField(fields []string, values ...any) []Movie",
		"func (d MovieDataAccessor) FindOrdinalsById(value int64) []int32",
		"func (d MovieDataAccessor) FindMatchesById(value int64) []Movie",
		"func (d MovieDataAccessor) FindFirstById(value int64) (Movie, bool)",
		"func (d MovieDataAccessor) FindByUniqueKey(fields []string, values ...any) (Movie, bool)",
		"func (d MovieDataAccessor) PrimaryKeyFields() []string",
		"func (d MovieDataAccessor) PrimaryKeyIndex() (*index.FieldIndex, error)",
		"func (d MovieDataAccessor) FindByPrimaryKey(id int64) (Movie, bool)",
		"func (t MovieTypeAPI) Get(ordinal int32) (Movie, bool)",
		"func (t MovieTypeAPI) Id(ordinal int32) (int64, bool)",
		"func (t MovieTypeAPI) Lead(ordinal int32) (Actor, bool)",
		"func (r Movie) IsTitleEqual(value string) bool",
		"func (t MovieTypeAPI) IsTitleEqual(ordinal int32, value string) bool",
		"func (r Movie) LeadAsInt64() (int64, bool)",
		"func (t MovieTypeAPI) LeadAsInt64(ordinal int32) (int64, bool)",
		"func (a HollowAPI) MovieOrdinals() []int32",
		"func (a HollowAPI) MovieRecords() []Movie",
		"func (a HollowAPI) ForEachMovie(fn func(Movie) bool)",
		"func (a HollowAPI) MovieFieldIndex(fields ...string) (*index.FieldIndex, error)",
		"func (a HollowAPI) MovieUniqueKeyIndex(fields ...string) (*index.UniqueKey, error)",
		"func (a HollowAPI) FindMovieOrdinalsByField(fields []string, values ...any) []int32",
		"func (a HollowAPI) FindMovieMatchesByField(fields []string, values ...any) []Movie",
		"func (a HollowAPI) FindMovieOrdinalsById(value int64) []int32",
		"func (a HollowAPI) FindMovieMatchesById(value int64) []Movie",
		"func (a HollowAPI) FindMovieFirstById(value int64) (Movie, bool)",
		"func (a HollowAPI) FindMovieMatchesByLeadOrdinal(value int32) []Movie",
		"func (a HollowAPI) FindMovieByUniqueKey(fields []string, values ...any) (Movie, bool)",
		"func (a HollowAPI) MoviePrimaryKeyFields() []string",
		"func (a HollowAPI) MoviePrimaryKeyIndex() (*index.FieldIndex, error)",
		"func (a HollowAPI) FindMovieByPrimaryKey(id int64) (Movie, bool)",
		"func (r Movie) Lead() (Actor, bool)",
		"func (r Movie) LeadOrdinal() (int32, bool)",
		"func (r Movie) Poster() ([]byte, bool)",
		"type ActorList struct",
		"func NewActorList(engine read.Engine, ordinal int32) (ActorList, bool)",
		"func (r ActorList) ElementOrdinals() []int32",
		"func (r ActorList) Element(index int) (Actor, bool)",
		"func (r ActorList) Elements() []Actor",
		"type ActorListTypeAPI struct",
		"func (t ActorListTypeAPI) ElementOrdinals(ordinal int32) []int32",
		"func (t ActorListTypeAPI) Elements(ordinal int32) []Actor",
		"func (a HollowAPI) ActorListOrdinals() []int32",
		"func (a HollowAPI) ActorListRecords() []ActorList",
		"func (a HollowAPI) ForEachActorList(fn func(ActorList) bool)",
		"type ActorSet struct",
		"func (r ActorSet) Elements() []Actor",
		"type ActorSetTypeAPI struct",
		"func (t ActorSetTypeAPI) Elements(ordinal int32) []Actor",
		"func (a HollowAPI) ActorSetRecords() []ActorSet",
		"type ActorMapEntry struct",
		"func (e ActorMapEntry) Key() (Actor, bool)",
		"func (e ActorMapEntry) Value() (Actor, bool)",
		"type ActorMap struct",
		"type ActorMapTypeAPI struct",
		"func (t ActorMapTypeAPI) TypedEntries(ordinal int32) []ActorMapEntry",
		"func (r ActorMap) Entries() []read.MapEntry",
		"func (r ActorMap) TypedEntries() []ActorMapEntry",
		"func (a HollowAPI) ActorMapRecords() []ActorMap",
	} {
		if !strings.Contains(text, want) {
			t.Fatalf("generated source missing %q:\n%s", want, text)
		}
	}
}

func TestGenerateAccessorsPrimaryKeyFieldPathTyping(t *testing.T) {
	actorSchema := must(schema.Object("Actor", []schema.Field{
		{Name: "id", Type: schema.Long},
	}, "id"))
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "lead", Type: schema.Reference, ReferencedType: "Actor"},
		{Name: "tenant", Type: schema.String},
	}, "lead.id", "tenant"))
	out, err := GenerateAccessors("movieapi", []schema.Schema{actorSchema, movieSchema})
	if err != nil {
		t.Fatalf("GenerateAccessors() error = %v", err)
	}
	text := string(out)
	for _, want := range []string{
		"func (a HollowAPI) MoviePrimaryKeyFields() []string { return []string{\"lead.id\", \"tenant\"} }",
		"func (a HollowAPI) FindMovieByPrimaryKey(id int64, tenant string) (Movie, bool)",
		"func (d MovieDataAccessor) FindByPrimaryKey(id int64, tenant string) (Movie, bool)",
		"matches := idx.Find(id, tenant)",
	} {
		if !strings.Contains(text, want) {
			t.Fatalf("generated source missing %q:\n%s", want, text)
		}
	}
}

func TestGenerateAccessorsReferenceStringShortcutHelpers(t *testing.T) {
	nameSchema := must(schema.Object("NameBox", []schema.Field{
		{Name: "value", Type: schema.String},
	}))
	actorSchema := must(schema.Object("Actor", []schema.Field{
		{Name: "name", Type: schema.Reference, ReferencedType: "NameBox"},
	}))
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "lead", Type: schema.Reference, ReferencedType: "Actor"},
	}, "lead.name.value"))
	out, err := GenerateAccessors("movieapi", []schema.Schema{nameSchema, actorSchema, movieSchema})
	if err != nil {
		t.Fatalf("GenerateAccessors() error = %v", err)
	}
	text := string(out)
	for _, want := range []string{
		"func (r Movie) LeadAsString() (string, bool)",
		"func (r Movie) IsLeadAsStringEqual(value string) bool",
		"func (t MovieTypeAPI) LeadAsString(ordinal int32) (string, bool)",
		"func (t MovieTypeAPI) IsLeadAsStringEqual(ordinal int32, value string) bool",
		"func (a HollowAPI) FindMovieByPrimaryKey(value string) (Movie, bool)",
	} {
		if !strings.Contains(text, want) {
			t.Fatalf("generated source missing %q:\n%s", want, text)
		}
	}
}

func TestGenerateAccessorsWithOptionsCustomAPIName(t *testing.T) {
	movieSchema := must(schema.Object("Movie", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
	out, err := GenerateAccessorsWithOptions("movieapi", []schema.Schema{movieSchema}, GenerateOptions{APIName: "movie_dataset"})
	if err != nil {
		t.Fatalf("GenerateAccessorsWithOptions() error = %v", err)
	}
	text := string(out)
	for _, want := range []string{
		"type MovieDataset struct",
		"func NewMovieDataset(engine read.Engine) MovieDataset",
		"func (a MovieDataset) Movie(ordinal int32) (Movie, bool)",
	} {
		if !strings.Contains(text, want) {
			t.Fatalf("generated source missing %q:\n%s", want, text)
		}
	}
}

func TestGenerateAccessorsWithOptionsGetterPrefix(t *testing.T) {
	actorSchema := must(schema.Object("Actor", []schema.Field{{Name: "id", Type: schema.Long}}, "id"))
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "lead", Type: schema.Reference, ReferencedType: "Actor"},
	}, "id"))
	out, err := GenerateAccessorsWithOptions("movieapi", []schema.Schema{actorSchema, movieSchema}, GenerateOptions{GetterPrefix: "get"})
	if err != nil {
		t.Fatalf("GenerateAccessorsWithOptions() error = %v", err)
	}
	text := string(out)
	for _, want := range []string{
		"func (r Movie) GetId() (int64, bool)",
		"func (r Movie) GetLeadOrdinal() (int32, bool)",
		"func (r Movie) GetLead() (Actor, bool)",
		"func (t MovieTypeAPI) GetId(ordinal int32) (int64, bool)",
		"func (t MovieTypeAPI) GetLeadOrdinal(ordinal int32) (int32, bool)",
		"func (t MovieTypeAPI) GetLead(ordinal int32) (Actor, bool)",
	} {
		if !strings.Contains(text, want) {
			t.Fatalf("generated source missing %q:\n%s", want, text)
		}
	}
}

func TestGenerateAccessorsWithOptionsBooleanIsPrefix(t *testing.T) {
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "active", Type: schema.Boolean},
	}, "id"))
	out, err := GenerateAccessorsWithOptions("movieapi", []schema.Schema{movieSchema}, GenerateOptions{BooleanIsPrefix: true})
	if err != nil {
		t.Fatalf("GenerateAccessorsWithOptions() error = %v", err)
	}
	text := string(out)
	for _, want := range []string{
		"func (r Movie) IsActive() (bool, bool)",
		"func (t MovieTypeAPI) IsActive(ordinal int32) (bool, bool)",
	} {
		if !strings.Contains(text, want) {
			t.Fatalf("generated source missing %q:\n%s", want, text)
		}
	}
}

func TestGenerateAccessorsObjectWithoutPrimaryKeyStillGeneratesIndexAndRecordHelpers(t *testing.T) {
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "id", Type: schema.Long},
		{Name: "title", Type: schema.String},
	}))
	out, err := GenerateAccessors("movieapi", []schema.Schema{movieSchema})
	if err != nil {
		t.Fatalf("GenerateAccessors() error = %v", err)
	}
	text := string(out)
	for _, want := range []string{
		"import (",
		"\"github.com/shadow-technologies/hollow-native/go/index\"",
		"func (a HollowAPI) MovieFieldIndex(fields ...string) (*index.FieldIndex, error)",
		"func (a HollowAPI) MovieUniqueKeyIndex(fields ...string) (*index.UniqueKey, error)",
		"func (a HollowAPI) FindMovieMatchesByField(fields []string, values ...any) []Movie",
		"func (a HollowAPI) FindMovieMatchesById(value int64) []Movie",
		"type MovieTypeAPI struct",
		"type MovieDataAccessor struct",
		"func (a HollowAPI) MovieOrdinals() []int32",
		"func (a HollowAPI) MovieRecords() []Movie",
	} {
		if !strings.Contains(text, want) {
			t.Fatalf("generated source missing %q:\n%s", want, text)
		}
	}
}

func TestGenerateAccessorsPrimaryKeyFallbackToVariadicForUnsupportedType(t *testing.T) {
	movieSchema := must(schema.Object("Movie", []schema.Field{
		{Name: "payload", Type: schema.Bytes},
	}, "payload"))
	out, err := GenerateAccessors("movieapi", []schema.Schema{movieSchema})
	if err != nil {
		t.Fatalf("GenerateAccessors() error = %v", err)
	}
	text := string(out)
	for _, want := range []string{
		"func (a HollowAPI) FindMovieByPrimaryKey(values ...any) (Movie, bool)",
		"func (d MovieDataAccessor) FindByPrimaryKey(values ...any) (Movie, bool)",
	} {
		if !strings.Contains(text, want) {
			t.Fatalf("generated source missing %q:\n%s", want, text)
		}
	}
}

func must(s schema.Schema, err error) schema.Schema {
	if err != nil {
		panic(err)
	}
	return s
}
