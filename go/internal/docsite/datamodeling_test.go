// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/model-data.md: structs, and the schemas they map to.

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"math"
	"testing"
	"time"

	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Measurement struct {
	Count    int32   `hollow:"count"`
	Total    int64   `hollow:"total"`
	Ratio    float32 `hollow:"ratio"`
	Precise  float64 `hollow:"precise"`
	Valid    bool    `hollow:"valid"`
	Label    string  `hollow:"label"`             // a reference to String
	Code     string  `hollow:"code,inline"`       // stored in the record
	Payload  []byte  `hollow:"payload"`           // nil is null
	Optional *int32  `hollow:"optional"`          // a reference to Integer; nil is null
	Inlined  *int32  `hollow:"inlined,inline"`    // stored in the record; nil is null
	Counted  int32   `hollow:"counted,reference"` // a reference to Integer
}

type Award struct {
	Name    string `hollow:"name,type=AwardName"`
	MovieID int64  `hollow:"movieId"`
	ActorID int64  `hollow:"actorId"`
}

type Show struct {
	ID       int64            `hollow:"id,key"`
	Category Category         `hollow:"category,type=Genre"`
	Tags     []string         `hollow:"tags,set,elemtype=Tag"`
	Ratings  map[string]int32 `hollow:"ratings,keytype=Region,valuetype=Rating"`
	Seasons  []Season         `hollow:"seasons"`
	Cache    []byte           `hollow:"-"` // not part of the data model
	notes    string           // unexported: not part of the data model
}

type Category struct {
	Name string `hollow:"name"`
}

type Season struct {
	Number   int32 `hollow:"number"`
	Episodes int32 `hollow:"episodes"`
}

// Studio is named by its HollowTypeName method rather than by its Go name.
type Studio struct {
	Name string `hollow:"name,inline"`
}

func (Studio) HollowTypeName() string { return "ProductionCompany" }

type ShowRating struct {
	Show    Show   `hollow:"show,key"`
	Country string `hollow:"country,key"`
	Value   string `hollow:"value"`
}

// MaturityRating is an enum: its HollowEnum method makes it map as a Java
// enum does.
type MaturityRating string

func (MaturityRating) HollowEnum() {}

type Episode struct {
	ShowID  int64          `hollow:"showId"`
	Number  int32          `hollow:"number"`
	Rating  MaturityRating `hollow:"rating"`
	AirDate time.Time      `hollow:"airDate"`
}

// The primary key and the shard count, as Java's @HollowPrimaryKey and
// @HollowShardLargeType annotations declare them on a class.
func (Episode) HollowPrimaryKey() []string { return []string{"showId", "number"} }
func (Episode) HollowNumShards() int       { return 4 }

type Credits struct {
	Cast   []Actor          `hollow:"cast,set"`                                    // hashed by Actor's primary key
	ByName []Actor          `hollow:"byName,set,type=ActorsByName,hash=actorName"` // hashed by name
	Roles  map[string]Actor `hollow:"roles"`                                       // keys hashed by String's value
}

func printSchemas(w io.Writer, prototype any) error {
	schemas, err := write.StructSchemas(prototype)
	if err != nil {
		return err
	}
	for _, s := range schemas {
		fmt.Fprintln(w, s.String())
	}
	return nil
}

const movieSchemaText = `
Movie @PrimaryKey(id) {
	long id;
	string title;
	int releaseYear;
	SetOfActor actors;
}

SetOfActor Set<Actor> @HashKey(actorId);

Actor @PrimaryKey(actorId) {
	long actorId;
	string actorName;
}
`

func newProducerFromSchemaText(publisher producer.Publisher) (*producer.Producer, error) {
	schemas, err := schema.ParseAll(movieSchemaText)
	if err != nil {
		return nil, err
	}
	p, err := producer.New(publisher)
	if err != nil {
		return nil, err
	}
	if err := p.InitializeDataModel(schemas...); err != nil {
		return nil, err
	}
	return p, nil
}

func TestDataModeling(t *testing.T) {
	var out bytes.Buffer
	for _, prototype := range []any{Measurement{}, Award{}, Show{}, Studio{}, ShowRating{}, Episode{}, Credits{}} {
		if err := printSchemas(&out, prototype); err != nil {
			t.Fatal(err)
		}
		fmt.Fprintln(&out, "--")
	}
	checkOutput(t, "data-modeling", out.String())
	_ = Show{notes: ""}

	// The structs' records are accepted as they are declared.
	e := write.New()
	five := int32(5)
	for _, v := range []any{
		Measurement{Label: "a", Code: "b", Payload: []byte{1}, Optional: &five, Counted: 7},
		Episode{ShowID: 1, Number: 2, Rating: "PG", AirDate: time.Date(2024, 5, 1, 20, 0, 0, 0, time.UTC)},
		Credits{Cast: []Actor{{ActorID: 1, ActorName: "A"}}, Roles: map[string]Actor{"lead": {ActorID: 1, ActorName: "A"}}},
	} {
		if _, err := write.AddStruct(e, v); err != nil {
			t.Fatal(err)
		}
	}
	if e.NumShards("Episode") != 4 {
		t.Fatalf("Episode has %d shards", e.NumShards("Episode"))
	}
	// A value the mapping cannot store unchanged is refused.
	if _, err := write.AddStruct(e, Measurement{Count: math.MinInt32}); err == nil {
		t.Fatal("math.MinInt32 was accepted")
	}

	// A producer initialized from schema text publishes the structs' records:
	// the text declares the schemas the Movie struct maps to.
	publisher := producer.NewInMemoryPublisher()
	p, err := newProducerFromSchemaText(publisher)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := publishMovies(context.Background(), p, catalog); err != nil {
		t.Fatal(err)
	}
	if len(publisher.SnapshotVersions()) != 1 {
		t.Fatal("no snapshot published")
	}
}
