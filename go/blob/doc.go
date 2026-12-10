// SPDX-License-Identifier: Apache-2.0

// Package blob holds what the producer, the consumer and tools share about
// Hollow blobs: their kinds and file names, the header every blob starts
// with, compression, and the announcement file of Hollow's filesystem
// layout.
//
// A blob is one file of a Hollow blob store: a snapshot holds a whole state,
// a delta turns one state into the next and a reverse delta turns it back.
// The packages
// [github.com/shadow-technologies/hollow-native/go/write] and
// [github.com/shadow-technologies/hollow-native/go/read] write and read
// their contents; this package reads only their [Header].
//
// # Filesystem layout
//
// Hollow's filesystem publisher, in Java and in Go, writes each blob to a
// file named by [LocalName]: snapshot-<version>, delta-<from>-<to> and
// reversedelta-<from>-<to>, and announces the latest version by writing it
// to the file [AnnouncementFile] with [WriteAnnouncement]; [ReadAnnouncement]
// reads it back. These two are the one implementation of the announcement
// file: the producer's FilesystemAnnouncer and the consumer's
// FilesystemAnnouncementWatcher use them.
//
// # Compression
//
// A [Compressor] compresses every blob a producer publishes and
// decompresses it for consumers (Java's BlobCompressor); configure the same
// one on both sides. [NoCompression] and [GzipCompression] are provided.
//
// # Concurrency
//
// The functions and the compressors have no shared state and may be used
// concurrently. A [Reader] reads one blob from one goroutine.
package blob
