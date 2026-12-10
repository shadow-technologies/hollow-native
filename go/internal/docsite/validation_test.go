// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/validate.md.

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/internal/docsite/movieapi"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/producer/validation"
)

// TitleValidator fails a cycle in which a movie has no title.
type TitleValidator struct{}

func (TitleValidator) Name() string { return "TitleValidator" }

func (v TitleValidator) Validate(ctx context.Context, state *producer.ReadState) producer.ValidationResult {
	result := producer.NewValidationResult(v.Name())
	movieAPI := movieapi.NewMovieAPI(*state.Engine)
	var untitled []int64
	for movie := range movieAPI.AllMovie() {
		if title, ok := movie.Title(); !ok || title == "" {
			id, _ := movie.ID()
			untitled = append(untitled, id)
		}
	}
	if len(untitled) > 0 {
		return result.Detail("ids", fmt.Sprint(untitled)).Failed("movies without a title")
	}
	return result.Passed()
}

func newValidatedProducer(publisher producer.Publisher) (*producer.Producer, error) {
	duplicates, err := validation.NewDuplicateDataDetectionValidatorForStruct(Movie{})
	if err != nil {
		return nil, err
	}
	variance, err := validation.NewRecordCountVarianceValidator("Movie", 50)
	if err != nil {
		return nil, err
	}
	releaseYearUnchanged := validation.NewObjectModificationValidator("Movie",
		func(old, new movieapi.Movie) bool {
			oldYear, _ := old.ReleaseYear()
			newYear, _ := new.ReleaseYear()
			return oldYear == newYear
		},
		movieapi.NewMovieAPI,
		(*movieapi.MovieAPI).Movie)

	return producer.New(publisher, producer.WithValidator(
		duplicates,
		variance,
		validation.NewMinimumRecordCountValidator("Movie", 1),
		validation.NewNullPrimaryKeyFieldValidator("Movie"),
		releaseYearUnchanged,
		TitleValidator{},
	))
}

func reportValidation(w io.Writer, err error) {
	var failed *producer.ValidationStatusError
	if !errors.As(err, &failed) {
		return
	}
	for _, result := range failed.Status.Results {
		if !result.Passed() {
			fmt.Fprintln(w, result.Type, result.Name, "-", result.Message)
		}
	}
}

func TestValidation(t *testing.T) {
	ctx := context.Background()
	publisher := producer.NewInMemoryPublisher()
	p, err := newValidatedProducer(publisher)
	if err != nil {
		t.Fatal(err)
	}
	v1, err := publishMovies(ctx, p, movies)
	if err != nil {
		t.Fatal(err)
	}
	bad := []Movie{
		{ID: 1, Title: "The Matrix", ReleaseYear: 1999},
		{ID: 2, Title: "Beasts of No Nation", ReleaseYear: 2016}, // modified year
		{ID: 3, Title: "Pulp Fiction", ReleaseYear: 1994},
		{ID: 3, Title: "Pulp Fiction (Director's Cut)", ReleaseYear: 1994}, // duplicate key
		{ID: 4, ReleaseYear: 1990},                                         // no title
	}
	_, err = publishMovies(ctx, p, bad)
	if err == nil {
		t.Fatal("bad cycle succeeded")
	}
	var out bytes.Buffer
	reportValidation(&out, err)
	checkOutput(t, "validation", out.String())
	if p.LastVersion() != v1 {
		t.Errorf("producer at %d after a failed cycle, want %d", p.LastVersion(), v1)
	}
}
