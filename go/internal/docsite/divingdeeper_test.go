// SPDX-License-Identifier: Apache-2.0

package docsite

// Examples of docs/go/state-engines.md: state engines without a producer
// or consumer; and of the generic indexes of docs/go/index-and-query.md.

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"testing"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/index"
	"github.com/shadow-technologies/hollow-native/go/internal/docsite/movieapi"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

func writeSnapshot(w io.Writer, writeEngine *write.Engine, movies []Movie) error {
	for _, movie := range movies {
		if _, err := write.AddStruct(writeEngine, movie); err != nil {
			return err
		}
	}
	return writeEngine.WriteSnapshot(w)
}

func writeDelta(delta, reverseDelta io.Writer, writeEngine *write.Engine, movies []Movie) error {
	writeEngine.PrepareForNextCycle()
	for _, movie := range movies {
		if _, err := write.AddStruct(writeEngine, movie); err != nil {
			return err
		}
	}
	if err := writeEngine.WriteDelta(delta); err != nil {
		return err
	}
	return writeEngine.WriteReverseDelta(reverseDelta)
}

func readSnapshotAndDeltas(w io.Writer, snapshot, delta, reverseDelta []byte) error {
	readEngine, err := read.ReadSnapshot(bytes.NewReader(snapshot))
	if err != nil {
		return err
	}
	printPopulatedOrdinals(w, readEngine)

	if err := readEngine.ApplyDelta(bytes.NewReader(delta)); err != nil {
		return err
	}
	printPopulatedOrdinals(w, readEngine)

	// Applying the delta again fails, and leaves the engine as it was.
	err = readEngine.ApplyDelta(bytes.NewReader(delta))
	if errors.Is(err, read.ErrDeltaMismatch) {
		fmt.Fprintln(w, "delta refused: the engine is not at the delta's origin")
	}
	// The reverse delta takes it back.
	if err := readEngine.ApplyDelta(bytes.NewReader(reverseDelta)); err != nil {
		return err
	}
	printPopulatedOrdinals(w, readEngine)
	return findByPrimaryKey(w, readEngine)
}

func printPopulatedOrdinals(w io.Writer, engine read.Engine) {
	movies, ok := engine.Type("Movie")
	if !ok {
		return
	}
	for ordinal := range movies.Object.Ordinals() {
		title, _ := movies.Object.ReadString(ordinal, "title")
		fmt.Fprintln(w, ordinal, title)
	}
}

func findByPrimaryKey(w io.Writer, readEngine read.Engine) error {
	idx, err := index.NewPrimaryKey(readEngine, "Movie")
	if err != nil {
		return err
	}
	movieAPI := movieapi.NewMovieAPI(readEngine)
	if ordinal, ok := idx.Find(2); ok {
		title, _ := movieAPI.Movie(ordinal).Title()
		fmt.Fprintln(w, "Found movie:", title)
	}
	return nil
}

func followConsumer(c *consumer.Consumer) (*index.PrimaryKey, error) {
	idx, err := index.NewPrimaryKey(c.Engine(), "Movie")
	if err != nil {
		return nil, err
	}
	if err := idx.ListenForDeltaUpdates(c); err != nil {
		return nil, err
	}
	return idx, nil // call idx.DetachFromDeltaUpdates() when done with it
}

func findByCompoundKey(w io.Writer, readEngine read.Engine) error {
	idx, err := index.NewUniqueKey(readEngine, "Movie", "title", "releaseYear")
	if err != nil {
		return err
	}
	if idx.ContainsDuplicates() {
		for _, dup := range idx.DuplicateKeys(10) {
			fmt.Fprintln(w, "duplicate key:", dup.Key, "records:", dup.Count)
		}
	}
	if ordinal, ok := idx.Find("Event Horizon", 1997); ok {
		fmt.Fprintln(w, "Event Horizon (1997) is ordinal", ordinal)
	}
	return nil
}

func findByActor(w io.Writer, readEngine read.Engine) error {
	idx, err := index.NewHashIndex(readEngine, "Movie", "", "actors.element.actorId")
	if err != nil {
		return err
	}
	movieAPI := movieapi.NewMovieAPI(readEngine)
	matches := idx.FindMatches(102)
	fmt.Fprintln(w, "Matches:", matches.Len())
	for ordinal := range matches.All() {
		title, _ := movieAPI.Movie(ordinal).Title()
		fmt.Fprintln(w, "Starred in:", title)
	}
	return nil
}

func TestDivingDeeper(t *testing.T) {
	var out bytes.Buffer

	// Write a snapshot, a delta and a reverse delta.
	writeEngine := write.New()
	var snapshot, delta, reverseDelta bytes.Buffer
	if err := writeSnapshot(&snapshot, writeEngine, movies); err != nil {
		t.Fatal(err)
	}
	if err := writeDelta(&delta, &reverseDelta, writeEngine, updatedMovies); err != nil {
		t.Fatal(err)
	}
	if err := readSnapshotAndDeltas(&out, snapshot.Bytes(), delta.Bytes(), reverseDelta.Bytes()); err != nil {
		t.Fatal(err)
	}

	// Indexes over a richer data set.
	catalogEngine := write.New()
	var catalogSnapshot bytes.Buffer
	if err := writeSnapshot(&catalogSnapshot, catalogEngine, catalog); err != nil {
		t.Fatal(err)
	}
	catalogRead, err := read.ReadSnapshot(&catalogSnapshot)
	if err != nil {
		t.Fatal(err)
	}
	if err := findByCompoundKey(&out, catalogRead); err != nil {
		t.Fatal(err)
	}
	if err := findByActor(&out, catalogRead); err != nil {
		t.Fatal(err)
	}
	checkOutput(t, "diving-deeper", out.String())

	// An index that follows a consumer.
	ctx := context.Background()
	dir := t.TempDir()
	p, err := newProducer(dir)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := publishMovies(ctx, p, movies); err != nil {
		t.Fatal(err)
	}
	c, err := consumer.New(consumer.FilesystemRetriever{Root: dir})
	if err != nil {
		t.Fatal(err)
	}
	if err := c.Refresh(ctx); err != nil {
		t.Fatal(err)
	}
	idx, err := followConsumer(c)
	if err != nil {
		t.Fatal(err)
	}
	defer idx.DetachFromDeltaUpdates()
	if _, err := publishMovies(ctx, p, updatedMovies); err != nil {
		t.Fatal(err)
	}
	if err := c.Refresh(ctx); err != nil {
		t.Fatal(err)
	}
	if _, ok := idx.Find(5); !ok {
		t.Error("the index did not follow the delta")
	}
	if idx.LifecycleError() != nil {
		t.Error(idx.LifecycleError())
	}
}
