// SPDX-License-Identifier: Apache-2.0

package checksum_test

import (
	"bytes"
	"fmt"

	"github.com/shadow-technologies/hollow-native/go/checksum"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// A state reached with a delta has the checksum of the same version read
// from its snapshot, which is how a producer checks the delta it publishes.
func Example() {
	engine := write.New()
	movie, _ := schema.Parse(`Movie { long id; string title; }`)
	if err := engine.AddType(movie); err != nil {
		panic(err)
	}
	var v1, delta, v2 bytes.Buffer
	cycle := func(titles ...string) {
		for i, title := range titles {
			if _, err := engine.Add("Movie", write.Record{"id": int64(i), "title": title}); err != nil {
				panic(err)
			}
		}
	}
	cycle("The Matrix", "Heat")
	if err := engine.WriteSnapshot(&v1); err != nil {
		panic(err)
	}
	engine.PrepareForNextCycle()
	cycle("The Matrix", "Inception")
	if err := engine.WriteDelta(&delta); err != nil {
		panic(err)
	}
	if err := engine.WriteSnapshot(&v2); err != nil {
		panic(err)
	}

	followed, err := read.ReadSnapshot(&v1)
	if err != nil {
		panic(err)
	}
	before := checksum.ForEngine(followed)
	if err := followed.ApplyDelta(&delta); err != nil {
		panic(err)
	}
	loaded, err := read.ReadSnapshot(&v2)
	if err != nil {
		panic(err)
	}
	fmt.Println(checksum.ForEngine(followed) == checksum.ForEngine(loaded))
	fmt.Println(checksum.ForEngine(followed) == before)
	// Output:
	// true
	// false
}
