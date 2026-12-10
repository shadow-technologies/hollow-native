// SPDX-License-Identifier: Apache-2.0

package blob_test

import (
	"bytes"
	"fmt"
	"io"
	"os"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// ReadHeader reads the header of a blob without loading its records: its
// data model and header tags.
func ExampleReadHeader() {
	engine := write.New()
	movie, _ := schema.Parse(`Movie { long id; string title; }`)
	if err := engine.AddType(movie); err != nil {
		panic(err)
	}
	engine.SetHeaderTag("source", "example")
	var snapshot bytes.Buffer
	if err := engine.WriteSnapshot(&snapshot); err != nil {
		panic(err)
	}

	header, err := blob.ReadHeader(&snapshot)
	if err != nil {
		panic(err)
	}
	fmt.Println(header.BlobFormatVersion == blob.HeaderVersion)
	for _, s := range header.Schemas {
		fmt.Println(s.Name)
	}
	fmt.Println(header.HeaderTags["source"])
	// Output:
	// true
	// Movie
	// example
}

// The names of blobs in Hollow's filesystem layout.
func ExampleLocalName() {
	fmt.Println(blob.LocalName(blob.Snapshot, 0, 3))
	fmt.Println(blob.LocalName(blob.Delta, 3, 4))
	fmt.Println(blob.LocalName(blob.ReverseDelta, 4, 3))
	// Output:
	// snapshot-3
	// delta-3-4
	// reversedelta-4-3
}

// A Compressor round-trips a blob's bytes.
func ExampleGzipCompression() {
	var c blob.Compressor = blob.GzipCompression{}
	var compressed bytes.Buffer
	w, err := c.Compress(&compressed)
	if err != nil {
		panic(err)
	}
	io.WriteString(w, "blob contents")
	if err := w.Close(); err != nil {
		panic(err)
	}
	r, err := c.Decompress(&compressed)
	if err != nil {
		panic(err)
	}
	defer r.Close()
	data, _ := io.ReadAll(r)
	fmt.Println(string(data))
	// Output:
	// blob contents
}

// An announcement in Hollow's filesystem layout.
func ExampleWriteAnnouncement() {
	dir, err := os.MkdirTemp("", "hollow-announce")
	if err != nil {
		panic(err)
	}
	defer os.RemoveAll(dir)

	_, ok, _ := blob.ReadAnnouncement(dir)
	fmt.Println(ok)
	if err := blob.WriteAnnouncement(dir, 20261209120000001); err != nil {
		panic(err)
	}
	version, ok, err := blob.ReadAnnouncement(dir)
	fmt.Println(version, ok, err)
	// Output:
	// false
	// 20261209120000001 true <nil>
}
