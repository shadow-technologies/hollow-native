// SPDX-License-Identifier: Apache-2.0

package godriver

import (
	"context"
	"fmt"
	"time"

	"github.com/shadow-technologies/hollow-native/go/producer"
)

// The produce-mapped command: a fixed data model of structs, published
// through the struct mapping (WriteState.Add) over four cycles. The Java
// driver defines the same model as annotated classes
// (parity/java/src/com/shadow/hollow/parity/Mapped.java) and builds the
// same data with the same formulas; the suite's produce/object-mapper check
// compares what the two publish. Each struct is the Go counterpart of the
// Java class of the same name, with Go's default mapping where it matches
// Java's and a tag option where Java has an annotation.

const mappedCycles = 4

// mappedGenre is a Java enum.
type mappedGenre string

func (mappedGenre) HollowEnum()            {}
func (mappedGenre) HollowTypeName() string { return "Genre" }

var mappedGenres = []mappedGenre{"DRAMA", "COMEDY", "ACTION", "DOCUMENTARY"}

type mappedPerson struct {
	ID   int64  `hollow:"id,key"`
	Name string `hollow:"name,inline"`
}

func (mappedPerson) HollowTypeName() string { return "Person" }

func newMappedPerson(id int64) mappedPerson {
	return mappedPerson{ID: id, Name: fmt.Sprintf("Person %d", id)}
}

// mappedStudio is a nested object several movies share.
type mappedStudio struct {
	Name    string `hollow:"name"`
	Country string `hollow:"country,inline"`
}

func (mappedStudio) HollowTypeName() string { return "Studio" }

type mappedCountry struct {
	Code string `hollow:"code,inline"`
}

func (mappedCountry) HollowTypeName() string { return "Country" }

// mappedRelease is ReleaseInfo, renamed Release, with a compound primary
// key over a field path and a pinned shard count.
type mappedRelease struct {
	Country mappedCountry `hollow:"country"`
	Year    int32         `hollow:"year"`
}

func (mappedRelease) HollowTypeName() string     { return "Release" }
func (mappedRelease) HollowPrimaryKey() []string { return []string{"country.code", "year"} }
func (mappedRelease) HollowNumShards() int       { return 4 }

type mappedMovie struct {
	ID            int64            `hollow:"id,key"`
	Year          int32            `hollow:"year"`
	Runtime       int16            `hollow:"runtime"`
	AgeRating     int8             `hollow:"ageRating"`
	Grade         uint16           `hollow:"grade"`
	Released      bool             `hollow:"released"`
	Rating        float32          `hollow:"rating"`
	Score         float64          `hollow:"score"`
	Title         string           `hollow:"title"`
	Code          string           `hollow:"code,inline"`
	OriginalTitle string           `hollow:"originalTitle,type=MovieTitle"`
	Tagline       *string          `hollow:"tagline"`
	Budget        *int32           `hollow:"budget"`
	BoxOffice     *int64           `hollow:"boxOffice,inline"`
	SequelNumber  *int16           `hollow:"sequelNumber"`
	Region        *int8            `hollow:"region"`
	Initial       *uint16          `hollow:"initial"`
	Color         *bool            `hollow:"color"`
	Aspect        *float32         `hollow:"aspect"`
	Gross         *float64         `hollow:"gross"`
	Views         *int64           `hollow:"views"`
	Poster        []byte           `hollow:"poster"`
	Genre         mappedGenre      `hollow:"genre"`
	Premiere      *time.Time       `hollow:"premiere"`
	Studio        *mappedStudio    `hollow:"studio"`
	Cast          []mappedPerson   `hollow:"cast"`
	Tags          []string         `hollow:"tags,set"`
	Crew          []mappedPerson   `hollow:"crew,set"`
	CrewByName    []mappedPerson   `hollow:"crewByName,set,type=CrewByName,hash=name"`
	Ratings       map[string]int32 `hollow:"ratings"`
	Awards        map[string]int32 `hollow:"awards,type=Awards,keytype=AwardName,valuetype=AwardYear"`
	Keywords      []string         `hollow:"keywords,elemtype=Keyword"`
	Releases      []mappedRelease  `hollow:"releases,set,shards=2"`
	Cache         string           `hollow:"-"`
	note          string
}

func (mappedMovie) HollowTypeName() string { return "Movie" }

// mappedPresent reports whether movie id is part of the state of cycle c
// (1-based).
func mappedPresent(id, c int) bool { return id >= c && id <= 9+2*c && id%7 != c }

// mappedRevision is how many times movie id has changed by cycle c.
func mappedRevision(id, c int) int {
	r := 0
	for k := 2; k <= c; k++ {
		if (id*7+k)%5 == 0 {
			r++
		}
	}
	return r
}

func ptr[T any](v T) *T { return &v }

func newMappedMovie(i, c int, studios []*mappedStudio) mappedMovie {
	r := mappedRevision(i, c)
	m := mappedMovie{
		ID:            int64(i),
		Year:          int32(1990 + i + r),
		Runtime:       int16(90 + i),
		AgeRating:     int8(i%18 - 5),
		Grade:         uint16('A' + i%5),
		Released:      i%2 == 0,
		Rating:        float32(i%10) * 0.5,
		Score:         float64(i)*1.25 + float64(r),
		Title:         fmt.Sprintf("Title %d", i),
		Code:          fmt.Sprintf("C%d", i),
		OriginalTitle: fmt.Sprintf("Original %d", i%3),
		SequelNumber:  ptr(int16(i % 3)),
		Region:        ptr(int8(i%4 - 2)),
		Initial:       ptr(uint16('a' + i%26)),
		Color:         ptr(i%3 != 1),
		Aspect:        ptr(1.5 + float32(i%3)*0.25),
		Views:         ptr(int64(i)*100 + int64(r)),
		Genre:         mappedGenres[i%4],
		Cache:         "not published",
		note:          "not published",
	}
	if r > 0 {
		m.Title += fmt.Sprintf(" r%d", r)
	}
	if i%3 != 0 {
		m.Tagline = ptr(fmt.Sprintf("Tagline %d", i%4))
	}
	if i%4 != 0 {
		m.Budget = ptr(int32(i*1000 + r))
	}
	if i%5 != 0 {
		m.BoxOffice = ptr(int64(i) * 1000000)
	}
	if i%6 != 0 {
		m.Gross = ptr(float64(i) * 2.5)
	}
	if i%5 != 1 {
		m.Poster = []byte{byte(i), byte(i * 3), byte(r)}
	}
	if i%7 != 0 {
		m.Premiere = ptr(time.UnixMilli(1_600_000_000_000 + int64(i)*86_400_000 + int64(r)*1000))
	}
	if i%6 != 5 {
		m.Studio = studios[i%3]
	}
	if i%8 != 7 {
		m.Cast = []mappedPerson{newMappedPerson(int64(i % 5)), newMappedPerson(int64(i%5 + 1))}
		if r > 0 {
			m.Cast = append(m.Cast, newMappedPerson(int64(10+r)))
		}
	}
	m.Tags = []string{}
	if i%9 != 0 {
		m.Tags = []string{fmt.Sprintf("tag%d", i%3), fmt.Sprintf("tag%d", i%4+10)}
	}
	m.Crew = []mappedPerson{newMappedPerson(int64(i % 4)), newMappedPerson(int64(i%4 + 2))}
	m.CrewByName = []mappedPerson{newMappedPerson(int64(i % 4)), newMappedPerson(int64(i%4 + 2))}
	m.Ratings = map[string]int32{"imdb": int32(i % 10), "rt": int32((i*7)%100 + r)}
	m.Awards = map[string]int32{}
	if i%2 == 0 {
		m.Awards[fmt.Sprintf("Best %d", i%3)] = int32(2000 + i)
	}
	m.Keywords = []string{fmt.Sprintf("kw%d", i%5), fmt.Sprintf("kw%d", i%2)}
	m.Releases = []mappedRelease{{mappedCountry{"US"}, int32(2000 + i%3)}, {mappedCountry{"UK"}, 2001}}
	return m
}

// produceMapped publishes versions 1..mappedCycles into --out.
func produceMapped(a arguments) error {
	out, err := a.require("out")
	if err != nil {
		return err
	}
	publisher, err := producer.NewFilesystemPublisher(out)
	if err != nil {
		return err
	}
	version := int64(0)
	p, err := producer.New(publisher,
		producer.WithNumStatesBetweenSnapshots(0),
		producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { version++; return version })))
	if err != nil {
		return err
	}
	if err := p.InitializeDataModelFromStructs(mappedMovie{}); err != nil {
		return err
	}
	studios := []*mappedStudio{{"Studio 0", "US"}, {"Studio 1", "UK"}, {"Studio 2", "FR"}}
	for c := 1; c <= mappedCycles; c++ {
		_, err := p.RunCycle(context.Background(), func(s *producer.WriteState) error {
			for i := 1; i <= 9+2*mappedCycles; i++ {
				if mappedPresent(i, c) {
					if _, err := s.Add(newMappedMovie(i, c, studios)); err != nil {
						return err
					}
				}
			}
			return nil
		})
		if err != nil {
			return fmt.Errorf("cycle %d: %w", c, err)
		}
	}
	return nil
}
