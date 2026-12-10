// SPDX-License-Identifier: Apache-2.0

// Package testmodel is a data model that exercises every rule of the
// struct mapping. Tests map it both through reflection (write.StructSchemas)
// and from this source file (hollow-codegen --go-source) and compare.
package testmodel

import "time"

// Genre is an enum.
type Genre string

// HollowEnum makes Genre an enum.
func (Genre) HollowEnum() {}

// Title is a scalar type with a name of its own.
type Title string

// HollowTypeName names Title's boxed type.
func (Title) HollowTypeName() string { return "MovieTitle" }

// Country is referenced by Release, whose primary key reaches into it.
type Country struct {
	Code string `hollow:"code,inline"`
	Name string
}

// Release has a compound primary key over a field path, and a pinned
// shard count.
type Release struct {
	Country Country
	Year    int32
	Date    time.Time `hollow:"date"`
}

// HollowPrimaryKey declares Release's primary key.
func (Release) HollowPrimaryKey() []string { return []string{"country.code", "year"} }

// HollowNumShards pins Release's shard count.
func (Release) HollowNumShards() int { return 4 }

// Audit is embedded in Movie: its fields are promoted.
type Audit struct {
	CreatedBy string `hollow:"createdBy,inline"`
	Revision  int64
}

// Person is a top-level type and an element.
type Person struct {
	ID   int64 `hollow:"id,key"`
	Name string
}

// Studio is named by its method.
type Studio struct {
	Name string `hollow:"name,inline"`
}

// HollowTypeName names Studio's type.
func (Studio) HollowTypeName() string { return "ProductionCompany" }

// Movie uses every option.
type Movie struct {
	Audit
	ID         int64   `hollow:"id,key"`
	Title      string  `hollow:"title"`
	Display    Title   `hollow:"display"`
	Inline     string  `hollow:"inline,inline"`
	Maybe      *string `hollow:"maybe"`
	Count      int
	I8         int8
	I16        int16
	I32        int32
	U8         uint8
	U16        uint16
	U32        uint32
	U64        uint64
	F32        float32
	F64        float64
	Flag       bool
	Blob       []byte
	OptInt     *int32
	OptInline  *int64 `hollow:"optInline,inline"`
	RefInt     int32  `hollow:"refInt,reference"`
	Renamed    string `hollow:"renamed,type=AltTitle"`
	Genre      Genre
	Genres     []Genre `hollow:"genres,set"`
	Studio     *Studio
	Director   Person              `hollow:"director"`
	Cast       []Person            `hollow:"cast,shards=2"`
	CastSet    []*Person           `hollow:"castSet,set,type=CastSet"`
	ByName     []Person            `hollow:"byName,set,type=PeopleByName,hash=name"`
	Unhashed   []Person            `hollow:"unhashed,set,type=UnhashedPeople,hash="`
	Tags       []string            `hollow:"tags,set,elemtype=Tag"`
	Scores     map[string]float64  `hollow:"scores"`
	Named      map[string]int32    `hollow:"named,type=Ratings,keytype=Region,valuetype=Rating"`
	ByPerson   map[Person][]string `hollow:"byPerson"`
	Releases   []Release           `hollow:"releases,set"`
	Nested     [][]int16           `hollow:"nested"`
	Updated    *time.Time          `hollow:"updated"`
	Skipped    string              `hollow:"-"`
	unexported int
}
