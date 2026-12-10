// SPDX-License-Identifier: Apache-2.0

package validation_test

import (
	"context"
	"errors"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/internal/readme/movieapi"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/producer/validation"
)

// MovieRecord maps to the type the generated movieapi package reads:
//
//	MovieRecord @PrimaryKey(id) { long id; string title; int releaseYear; }
type MovieRecord struct {
	ID          int64  `hollow:"id,key"`
	Title       string `hollow:"title,inline"`
	ReleaseYear int32  `hollow:"releaseYear"`
}

// exampleProducer returns a producer with the given validators, which publishes
// into memory and mints versions 1, 2, 3, ...
func exampleProducer(validators ...producer.Validator) *producer.Producer {
	var version int64
	p, err := producer.New(producer.NewInMemoryPublisher(),
		producer.WithBlobStager(producer.NewInMemoryBlobStager()),
		producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { version++; return version })),
		producer.WithValidator(validators...))
	if err != nil {
		panic(err)
	}
	if err := p.InitializeDataModelFromStructs(MovieRecord{}); err != nil {
		panic(err)
	}
	return p
}

// publishMovies runs a cycle that adds movies, and returns the names of the
// validators that failed it. The names are those of Java's validators.
func publishMovies(p *producer.Producer, movies ...MovieRecord) []string {
	_, err := p.RunCycle(context.Background(), func(s *producer.WriteState) error {
		for _, m := range movies {
			if _, err := s.Add(m); err != nil {
				return err
			}
		}
		return nil
	})
	var failed *producer.ValidationStatusError
	if !errors.As(err, &failed) {
		if err != nil {
			panic(err)
		}
		return nil
	}
	var names []string
	for _, r := range failed.Status.Results {
		if !r.Passed() {
			names = append(names, r.Name)
		}
	}
	return names
}

// Two records with the same primary key fail the cycle.
func Example() {
	dups, err := validation.NewDuplicateDataDetectionValidatorForStruct(MovieRecord{})
	if err != nil {
		panic(err)
	}
	p := exampleProducer(dups, validation.NewMinimumRecordCountValidator("MovieRecord", 1))

	fmt.Println(publishMovies(p, MovieRecord{ID: 1, Title: "The Matrix"}, MovieRecord{ID: 2, Title: "Heat"}))
	fmt.Println(publishMovies(p, MovieRecord{ID: 1, Title: "The Matrix"}, MovieRecord{ID: 1, Title: "Matrix"}))
	fmt.Println(publishMovies(p))
	// Output:
	// []
	// [com.netflix.hollow.api.producer.validation.DuplicateDataDetectionValidator_MovieRecord]
	// [MinimumRecordCountValidator_MovieRecord]
}

// A validation result carries Java's message and details.
func ExampleDuplicateDataDetectionValidator() {
	dups := validation.NewDuplicateDataDetectionValidator("MovieRecord")
	p := exampleProducer(dups)
	_, err := p.RunCycle(context.Background(), func(s *producer.WriteState) error {
		for _, title := range []string{"The Matrix", "Matrix"} {
			if _, err := s.Add(MovieRecord{ID: 1, Title: title}); err != nil {
				return err
			}
		}
		return nil
	})
	var failed *producer.ValidationStatusError
	if errors.As(err, &failed) {
		r := failed.Status.Results[0]
		fmt.Println(r.Type)
		fmt.Println(r.Message)
	}
	// Output:
	// FAILED
	// Duplicate keys found for type MovieRecord. Primarykey in schema is [id]. Duplicate IDs are: [1] (count=2) ... (1 distinct keys that each have duplicate records affecting 2 records; showing at most 10 keys)
}

// A cycle may change the number of records by at most a given percentage.
func ExampleRecordCountVarianceValidator() {
	variance, err := validation.NewRecordCountVarianceValidator("MovieRecord", 50)
	if err != nil {
		panic(err)
	}
	p := exampleProducer(variance)
	movies := func(n int) []MovieRecord {
		var out []MovieRecord
		for i := range n {
			out = append(out, MovieRecord{ID: int64(i), Title: fmt.Sprint("Movie ", i)})
		}
		return out
	}
	fmt.Println(publishMovies(p, movies(10)...)) // the first cycle has nothing to compare with
	fmt.Println(publishMovies(p, movies(14)...)) // 40% more
	fmt.Println(publishMovies(p, movies(4)...))  // 71% fewer
	// Output:
	// []
	// []
	// [com.netflix.hollow.api.producer.validation.RecordCountVarianceValidator_MovieRecord]
}

// An ObjectModificationValidator over a generated API: it refuses a cycle
// that changes the release year of a movie it already published.
func ExampleObjectModificationValidator() {
	sameYear := validation.NewObjectModificationValidator("MovieRecord",
		func(old, new movieapi.MovieRecord) bool {
			oldYear, _ := old.ReleaseYear()
			newYear, _ := new.ReleaseYear()
			return oldYear == newYear
		},
		movieapi.NewMovieAPI,
		(*movieapi.MovieAPI).MovieRecord)
	p := exampleProducer(sameYear)

	fmt.Println(publishMovies(p, MovieRecord{ID: 1, Title: "The Matrix", ReleaseYear: 1999}))
	fmt.Println(publishMovies(p, MovieRecord{ID: 1, Title: "The Matrix (remastered)", ReleaseYear: 1999}))
	fmt.Println(publishMovies(p, MovieRecord{ID: 1, Title: "The Matrix", ReleaseYear: 2003}))
	// Output:
	// []
	// []
	// [ObjectModificationValidator_MovieRecord]
}
