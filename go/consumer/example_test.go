// SPDX-License-Identifier: Apache-2.0

package consumer_test

import (
	"context"
	"fmt"
	"os"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/producer"
	"github.com/shadow-technologies/hollow-native/go/read"
)

type Movie struct {
	ID    int64  `hollow:"id,key"`
	Title string `hollow:"title,inline"`
}

// publishVersions publishes one version per list of titles, as versions 1,
// 2, 3, ..., and returns the publisher holding the blobs.
func publishVersions(versions ...[]string) *producer.InMemoryPublisher {
	publisher := producer.NewInMemoryPublisher()
	var version int64
	p, err := producer.New(publisher,
		producer.WithBlobStager(producer.NewInMemoryBlobStager()),
		producer.WithVersionMinter(producer.VersionMinterFunc(func() int64 { version++; return version })))
	if err != nil {
		panic(err)
	}
	for _, titles := range versions {
		_, err := p.RunCycle(context.Background(), func(s *producer.WriteState) error {
			for i, title := range titles {
				if _, err := s.Add(Movie{ID: int64(i + 1), Title: title}); err != nil {
					return err
				}
			}
			return nil
		})
		if err != nil {
			panic(err)
		}
	}
	return publisher
}

// titles reads the titles of a state's movies.
func titles(e read.Engine) []string {
	movies, ok := e.Type("Movie")
	if !ok {
		return nil
	}
	var out []string
	for o := range movies.Object.Ordinals() {
		title, _ := movies.Object.ReadString(o, "title")
		out = append(out, title)
	}
	return out
}

// A consumer loads a version, then follows the producer to later ones with
// deltas. An engine taken before a refresh keeps reading its version.
func Example() {
	ctx := context.Background()
	publisher := publishVersions(
		[]string{"The Matrix"},
		[]string{"The Matrix", "Heat"},
		[]string{"The Matrix", "Heat", "Inception"},
	)
	c, err := consumer.New(publisher.Retriever())
	if err != nil {
		panic(err)
	}
	if err := c.RefreshTo(ctx, 1); err != nil {
		panic(err)
	}
	before := c.Engine()

	// Without an announcement watcher, Refresh moves to the latest version
	// the blob store reaches.
	if err := c.Refresh(ctx); err != nil {
		panic(err)
	}
	fmt.Println(c.Version(), titles(c.Engine()))
	fmt.Println(titles(before))
	// Output:
	// 3 [The Matrix Heat Inception]
	// [The Matrix]
}

// A refresh listener sees each transition of a refresh. Embedding
// BaseRefreshListener implements the events it does not care about.
type transitionPrinter struct {
	consumer.BaseRefreshListener
}

func (transitionPrinter) BlobLoaded(b consumer.Blob) { fmt.Println("loaded", b) }

func (transitionPrinter) RefreshSuccessful(before, after, requested int64) {
	fmt.Println("refreshed to", after)
}

// RefreshTo moves forward with deltas and back with reverse deltas.
func ExampleConsumer_RefreshTo() {
	ctx := context.Background()
	publisher := publishVersions([]string{"The Matrix"}, []string{"Heat"}, []string{"Inception"})
	c, err := consumer.New(publisher.Retriever(), consumer.WithRefreshListener(transitionPrinter{}))
	if err != nil {
		panic(err)
	}
	for _, version := range []int64{1, 3, 2} {
		if err := c.RefreshTo(ctx, version); err != nil {
			panic(err)
		}
	}
	fmt.Println(titles(c.Engine()))
	// Output:
	// loaded snapshot-1
	// refreshed to 1
	// loaded delta-1-2
	// loaded delta-2-3
	// refreshed to 3
	// loaded reversedelta-3-2
	// refreshed to 2
	// [Heat]
}

// A version hold keeps a version addressable by number, and two holds give
// the records that changed between their versions.
func ExampleConsumer_HoldVersion() {
	ctx := context.Background()
	publisher := publishVersions([]string{"The Matrix", "Heat"}, []string{"The Matrix", "Inception"})
	c, err := consumer.New(publisher.Retriever())
	if err != nil {
		panic(err)
	}
	v1, err := c.HoldVersion(ctx, 1)
	if err != nil {
		panic(err)
	}
	defer v1.Close()
	v2, err := c.HoldVersion(ctx, 2)
	if err != nil {
		panic(err)
	}
	defer v2.Close()

	diff, err := v2.DiffFrom(v1)
	if err != nil {
		panic(err)
	}
	movies1, _ := v1.Engine().Type("Movie")
	movies2, _ := v2.Engine().Type("Movie")
	for o := range diff.Removed["Movie"].All() {
		title, _ := movies1.Object.ReadString(o, "title")
		fmt.Println("removed", title)
	}
	for o := range diff.Added["Movie"].All() {
		title, _ := movies2.Object.ReadString(o, "title")
		fmt.Println("added", title)
	}
	// Output:
	// removed Heat
	// added Inception
}

// A FilesystemRetriever reads the blobs a FilesystemPublisher writes, and a
// FilesystemAnnouncementWatcher the version a FilesystemAnnouncer announces.
func ExampleFilesystemRetriever() {
	dir, err := os.MkdirTemp("", "hollow-blobs")
	if err != nil {
		panic(err)
	}
	defer os.RemoveAll(dir)

	publisher, err := producer.NewFilesystemPublisher(dir)
	if err != nil {
		panic(err)
	}
	announcer, err := producer.NewFilesystemAnnouncer(dir)
	if err != nil {
		panic(err)
	}
	p, err := producer.New(publisher, producer.WithAnnouncer(announcer),
		producer.WithBlobStager(producer.NewInMemoryBlobStager()))
	if err != nil {
		panic(err)
	}
	version, err := p.RunCycle(context.Background(), func(s *producer.WriteState) error {
		_, err := s.Add(Movie{ID: 1, Title: "The Matrix"})
		return err
	})
	if err != nil {
		panic(err)
	}

	watcher, err := consumer.NewFilesystemAnnouncementWatcher(dir, 0)
	if err != nil {
		panic(err)
	}
	defer watcher.Close()
	c, err := consumer.New(consumer.FilesystemRetriever{Root: dir}, consumer.WithAnnouncementWatcher(watcher))
	if err != nil {
		panic(err)
	}
	if err := c.Refresh(context.Background()); err != nil {
		panic(err)
	}
	fmt.Println(c.Version() == version, titles(c.Engine()))
	// Output:
	// true [The Matrix]
}
