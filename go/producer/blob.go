// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"bufio"
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/consumer"
)

// BlobType is the kind of a published blob (HollowProducer.Blob.Type).
type BlobType int

// The blob types a cycle publishes.
const (
	// SnapshotBlob holds a whole state.
	SnapshotBlob BlobType = iota
	// DeltaBlob turns the previous state into the next one.
	DeltaBlob
	// ReverseDeltaBlob turns the next state back into the previous one.
	ReverseDeltaBlob
	// HeaderBlob holds only the blob header of a state: its schemas and
	// header tags.
	HeaderBlob
)

// Prefix returns the file name prefix of the blob type in Hollow's
// filesystem layout: "snapshot", "delta", "reversedelta" or "header".
func (t BlobType) Prefix() string {
	switch t {
	case SnapshotBlob:
		return "snapshot"
	case DeltaBlob:
		return "delta"
	case ReverseDeltaBlob:
		return "reversedelta"
	case HeaderBlob:
		return "header"
	}
	return "unknown"
}

// String returns the same name as [BlobType.Prefix].
func (t BlobType) String() string { return t.Prefix() }

// Blob is a staged blob of a cycle (HollowProducer.Blob). A snapshot or
// header blob has FromVersion VersionNone.
type Blob interface {
	// Type returns the kind of blob.
	Type() BlobType
	// FromVersion returns the version a delta or reverse delta starts
	// from, or VersionNone for a snapshot or header.
	FromVersion() int64
	// ToVersion returns the version the blob holds or leads to.
	ToVersion() int64
	// Size returns the blob's size in bytes.
	Size() int64
	// Open returns a reader of the blob's contents.
	Open() (io.ReadCloser, error)
}

// BlobName returns a blob's file name in Hollow's filesystem layout:
// snapshot-<to>, delta-<from>-<to>, reversedelta-<from>-<to>, header-<to>.
func BlobName(b Blob) string {
	switch b.Type() {
	case DeltaBlob, ReverseDeltaBlob:
		return fmt.Sprintf("%s-%d-%d", b.Type().Prefix(), b.FromVersion(), b.ToVersion())
	}
	return fmt.Sprintf("%s-%d", b.Type().Prefix(), b.ToVersion())
}

// StagedBlob is a blob held by a BlobStager until the cycle that wrote it
// ends.
type StagedBlob interface {
	Blob
	// Cleanup releases the staged contents.
	Cleanup() error
}

// BlobStager holds the blobs of a cycle between writing and publishing them
// (HollowProducer.BlobStager).
type BlobStager interface {
	// Stage writes a blob through write and returns it staged.
	Stage(blobType BlobType, fromVersion, toVersion int64, write func(io.Writer) error) (StagedBlob, error)
}

// NewInMemoryBlobStager returns a stager that keeps blobs in memory
// (HollowInMemoryBlobStager).
func NewInMemoryBlobStager() BlobStager { return memoryStager{} }

type memoryStager struct{}

func (memoryStager) Stage(t BlobType, from, to int64, write func(io.Writer) error) (StagedBlob, error) {
	var buf bytes.Buffer
	if err := write(&buf); err != nil {
		return nil, err
	}
	return &memoryBlob{blobInfo: blobInfo{t, from, to}, data: buf.Bytes()}, nil
}

type blobInfo struct {
	blobType BlobType
	from, to int64
}

func (b blobInfo) Type() BlobType     { return b.blobType }
func (b blobInfo) FromVersion() int64 { return b.from }
func (b blobInfo) ToVersion() int64   { return b.to }

type memoryBlob struct {
	blobInfo
	data []byte
}

func (b *memoryBlob) Size() int64 { return int64(len(b.data)) }
func (b *memoryBlob) Open() (io.ReadCloser, error) {
	return io.NopCloser(bytes.NewReader(b.data)), nil
}
func (b *memoryBlob) Cleanup() error { b.data = nil; return nil }

// NewFilesystemBlobStager returns a stager that writes blobs to files in
// dir (HollowFilesystemBlobStager), so a cycle's blobs need not fit in
// memory. An empty dir means the system's temporary directory.
func NewFilesystemBlobStager(dir string) BlobStager { return fsStager{dir: dir} }

type fsStager struct{ dir string }

func (s fsStager) Stage(t BlobType, from, to int64, write func(io.Writer) error) (StagedBlob, error) {
	dir := s.dir
	if dir == "" {
		dir = os.TempDir()
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return nil, fmt.Errorf("create staging directory: %w", err)
	}
	f, err := os.CreateTemp(dir, t.Prefix()+"-*.blob")
	if err != nil {
		return nil, fmt.Errorf("stage %s: %w", t, err)
	}
	b := &fileBlob{blobInfo: blobInfo{t, from, to}, path: f.Name()}
	w := bufio.NewWriterSize(f, 1<<16)
	err = write(w)
	if err == nil {
		err = w.Flush()
	}
	if cerr := f.Close(); err == nil {
		err = cerr
	}
	if err == nil {
		var info os.FileInfo
		if info, err = os.Stat(b.path); err == nil {
			b.size = info.Size()
		}
	}
	if err != nil {
		_ = os.Remove(b.path)
		return nil, fmt.Errorf("stage %s: %w", t, err)
	}
	return b, nil
}

type fileBlob struct {
	blobInfo
	path string
	size int64
}

func (b *fileBlob) Size() int64 { return b.size }
func (b *fileBlob) Open() (io.ReadCloser, error) {
	return os.Open(b.path)
}
func (b *fileBlob) Cleanup() error {
	if err := os.Remove(b.path); err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	return nil
}

// stageBlob stages a blob, compressed with the producer's compressor if it
// has one.
func (p *Producer) stageBlob(t BlobType, from, to int64, write func(io.Writer) error) (StagedBlob, error) {
	c := p.compressor
	if c == nil {
		return p.stager.Stage(t, from, to, write)
	}
	b, err := p.stager.Stage(t, from, to, func(w io.Writer) error {
		cw, err := c.Compress(w)
		if err != nil {
			return err
		}
		if err := write(cw); err != nil {
			_ = cw.Close()
			return err
		}
		return cw.Close()
	})
	if err != nil {
		return nil, err
	}
	return compressedBlob{b, c}, nil
}

// compressedBlob is a staged blob whose contents are compressed: Open
// returns them as published, openData decompressed.
type compressedBlob struct {
	StagedBlob
	c blob.Compressor
}

func (b compressedBlob) openData() (io.ReadCloser, error) {
	r, err := b.Open()
	if err != nil {
		return nil, err
	}
	d, err := b.c.Decompress(r)
	if err != nil {
		_ = r.Close()
		return nil, err
	}
	return readCloser{d, func() error { d.Close(); return r.Close() }}, nil
}

type readCloser struct {
	io.Reader
	close func() error
}

func (r readCloser) Close() error { return r.close() }

// openData opens a staged blob's uncompressed contents.
func openData(b Blob) (io.ReadCloser, error) {
	if c, ok := b.(interface{ openData() (io.ReadCloser, error) }); ok {
		return c.openData()
	}
	return b.Open()
}

// Publisher publishes the blobs of a cycle to a blob store
// (HollowProducer.Publisher). A cycle publishes a header blob, then, when
// it continues a delta chain, the delta and reverse delta, then the
// snapshot when one is due.
type Publisher interface {
	// Publish stores the blob's contents in the blob store, under a name
	// consumers can find it by (see [BlobName]). An error fails the cycle.
	Publish(ctx context.Context, blob Blob) error
}

// Withdrawer is implemented by a Publisher that can remove blobs it
// published. A cycle publishes its blobs before it checks their integrity
// and validates the new state; when either fails, or publishing itself
// fails part way, the producer withdraws the blobs the cycle published, so
// that they do not linger where consumers look for blobs (a consumer
// following deltas could otherwise reach a version that was rejected and
// never announced). Blobs are withdrawn in the reverse of the order they
// were published in: snapshot, reverse delta, delta, header. A blob that
// is already gone is not an error.
//
// Java's HollowProducer has no counterpart: it leaves a failed cycle's
// blobs in the blob store. A blob store written by Java, or through a
// Publisher without Withdraw, can therefore hold deltas to rejected
// versions; consumer.ChooseDelta makes retrievers steer around them.
//
// Blobs are not withdrawn when announcing fails, because the announcement
// may have reached consumers before the error was reported.
type Withdrawer interface {
	// Withdraw removes a blob Publish stored. It returns nil if the blob
	// is already gone.
	Withdraw(ctx context.Context, blob Blob) error
}

// PublisherFunc adapts a function to Publisher.
type PublisherFunc func(ctx context.Context, blob Blob) error

// Publish calls f.
func (f PublisherFunc) Publish(ctx context.Context, blob Blob) error { return f(ctx, blob) }

// Announcer makes a published version available to consumers
// (HollowProducer.Announcer).
type Announcer interface {
	// Announce tells consumers that version is the latest. An error fails
	// the cycle; the blobs it published stay in place.
	Announce(ctx context.Context, version int64) error
}

// AnnouncerFunc adapts a function to Announcer.
type AnnouncerFunc func(ctx context.Context, version int64) error

// Announce calls f.
func (f AnnouncerFunc) Announce(ctx context.Context, version int64) error { return f(ctx, version) }

// FilesystemPublisher publishes blobs into a directory with Hollow's
// filesystem layout (HollowFilesystemPublisher). Each blob is written under
// a temporary name and renamed into place, so a reader never sees a
// partial blob.
type FilesystemPublisher struct {
	dir string
}

// NewFilesystemPublisher returns a publisher into dir, creating it if
// needed.
func NewFilesystemPublisher(dir string) (*FilesystemPublisher, error) {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return nil, fmt.Errorf("create blob store directory: %w", err)
	}
	return &FilesystemPublisher{dir: dir}, nil
}

// Dir returns the directory blobs are published into.
func (p *FilesystemPublisher) Dir() string { return p.dir }

// Publish copies the blob to <dir>/<BlobName>.
func (p *FilesystemPublisher) Publish(ctx context.Context, blob Blob) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	src, err := blob.Open()
	if err != nil {
		return fmt.Errorf("open staged %s: %w", blob.Type(), err)
	}
	defer src.Close()
	return writeFileAtomic(filepath.Join(p.dir, BlobName(blob)), func(w io.Writer) error {
		_, err := io.Copy(w, src)
		return err
	})
}

// Withdraw removes <dir>/<BlobName>, which a failed cycle published.
func (p *FilesystemPublisher) Withdraw(ctx context.Context, blob Blob) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	if err := os.Remove(filepath.Join(p.dir, BlobName(blob))); err != nil && !errors.Is(err, os.ErrNotExist) {
		return fmt.Errorf("withdraw %s: %w", BlobName(blob), err)
	}
	return nil
}

// writeFileAtomic writes a file under a temporary name in the same
// directory, syncs it and renames it to path.
func writeFileAtomic(path string, write func(io.Writer) error) (err error) {
	f, err := os.CreateTemp(filepath.Dir(path), "."+filepath.Base(path)+".tmp-*")
	if err != nil {
		return err
	}
	defer func() {
		if err != nil {
			_ = f.Close()
			_ = os.Remove(f.Name())
		}
	}()
	w := bufio.NewWriterSize(f, 1<<16)
	if err = write(w); err != nil {
		return err
	}
	if err = w.Flush(); err != nil {
		return err
	}
	if err = f.Sync(); err != nil {
		return err
	}
	if err = f.Close(); err != nil {
		return err
	}
	return os.Rename(f.Name(), path)
}

// FilesystemAnnouncer announces a version by writing it, in decimal, to the
// file announced.version (blob.AnnouncementFile) in a directory, through a
// temporary file and a rename (HollowFilesystemAnnouncer). The file is
// written with blob.WriteAnnouncement and read back with
// blob.ReadAnnouncement, which the consumer's
// FilesystemAnnouncementWatcher uses.
type FilesystemAnnouncer struct {
	dir string
}

// NewFilesystemAnnouncer returns an announcer into dir, creating it if
// needed.
func NewFilesystemAnnouncer(dir string) (*FilesystemAnnouncer, error) {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return nil, fmt.Errorf("create announcement directory: %w", err)
	}
	return &FilesystemAnnouncer{dir: dir}, nil
}

// Announce writes version to the announcement file.
func (a *FilesystemAnnouncer) Announce(ctx context.Context, version int64) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	return blob.WriteAnnouncement(a.dir, version)
}

// InMemoryPublisher keeps published blobs in memory, for tests and tools.
type InMemoryPublisher struct {
	mu    sync.RWMutex
	blobs map[string][]byte
}

// NewInMemoryPublisher returns an empty in-memory publisher.
func NewInMemoryPublisher() *InMemoryPublisher {
	return &InMemoryPublisher{blobs: map[string][]byte{}}
}

// Publish stores a copy of the blob.
func (p *InMemoryPublisher) Publish(_ context.Context, blob Blob) error {
	r, err := blob.Open()
	if err != nil {
		return err
	}
	defer r.Close()
	data, err := io.ReadAll(r)
	if err != nil {
		return err
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	p.blobs[BlobName(blob)] = data
	return nil
}

// Withdraw removes a blob a failed cycle published.
func (p *InMemoryPublisher) Withdraw(_ context.Context, blob Blob) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	delete(p.blobs, BlobName(blob))
	return nil
}

func (p *InMemoryPublisher) get(name string) ([]byte, bool) {
	p.mu.RLock()
	defer p.mu.RUnlock()
	data, ok := p.blobs[name]
	return slices.Clone(data), ok
}

// Snapshot returns a published snapshot.
func (p *InMemoryPublisher) Snapshot(version int64) ([]byte, bool) {
	return p.get(fmt.Sprintf("snapshot-%d", version))
}

// Delta returns a published delta.
func (p *InMemoryPublisher) Delta(from, to int64) ([]byte, bool) {
	return p.get(fmt.Sprintf("delta-%d-%d", from, to))
}

// ReverseDelta returns a published reverse delta.
func (p *InMemoryPublisher) ReverseDelta(from, to int64) ([]byte, bool) {
	return p.get(fmt.Sprintf("reversedelta-%d-%d", from, to))
}

// Header returns a published header blob.
func (p *InMemoryPublisher) Header(version int64) ([]byte, bool) {
	return p.get(fmt.Sprintf("header-%d", version))
}

// Names returns the names of the published blobs, sorted.
func (p *InMemoryPublisher) Names() []string {
	p.mu.RLock()
	defer p.mu.RUnlock()
	names := make([]string, 0, len(p.blobs))
	for name := range p.blobs {
		names = append(names, name)
	}
	slices.Sort(names)
	return names
}

// SnapshotVersions returns the versions with a published snapshot,
// ascending.
func (p *InMemoryPublisher) SnapshotVersions() []int64 {
	var versions []int64
	for _, name := range p.Names() {
		var v int64
		if _, err := fmt.Sscanf(name, "snapshot-%d", &v); err == nil {
			versions = append(versions, v)
		}
	}
	slices.Sort(versions)
	return versions
}

// Retriever returns a consumer.BlobRetriever over the blobs published so
// far and later, for tests and tools: the in-memory counterpart of
// consumer.FilesystemRetriever. Among several deltas starting at one
// version it chooses with consumer.ChooseDelta.
func (p *InMemoryPublisher) Retriever() consumer.BlobRetriever { return inMemoryRetriever{p} }

type inMemoryRetriever struct{ p *InMemoryPublisher }

func (r inMemoryRetriever) SnapshotBlob(_ context.Context, desired int64) (consumer.Blob, bool, error) {
	best, found := int64(0), false
	for _, v := range r.p.SnapshotVersions() {
		if v <= desired && (!found || v > best) {
			best, found = v, true
		}
	}
	if !found {
		return consumer.Blob{}, false, nil
	}
	return consumer.SnapshotOf(best), true, nil
}

func (r inMemoryRetriever) DeltaBlob(_ context.Context, current, desired int64) (consumer.Blob, bool, error) {
	return r.deltaFrom(DeltaBlob, current, desired)
}

func (r inMemoryRetriever) ReverseDeltaBlob(_ context.Context, current, desired int64) (consumer.Blob, bool, error) {
	return r.deltaFrom(ReverseDeltaBlob, current, desired)
}

func (r inMemoryRetriever) deltaFrom(t BlobType, current, desired int64) (consumer.Blob, bool, error) {
	prefix := fmt.Sprintf("%s-%d-", t.Prefix(), current)
	var candidates []consumer.Blob
	for _, name := range r.p.Names() {
		rest, ok := strings.CutPrefix(name, prefix)
		if !ok {
			continue
		}
		if to, err := strconv.ParseInt(rest, 10, 64); err == nil {
			candidates = append(candidates, consumer.DeltaOf(current, to))
		}
	}
	b, ok := consumer.ChooseDelta(candidates, desired)
	return b, ok, nil
}

func (r inMemoryRetriever) OpenBlob(_ context.Context, b consumer.Blob) (io.ReadCloser, error) {
	data, ok := r.p.get(b.String())
	if !ok {
		return nil, fmt.Errorf("%s: %w", b, os.ErrNotExist)
	}
	return io.NopCloser(bytes.NewReader(data)), nil
}

// InMemoryAnnouncer remembers the last announced version, for tests and
// tools. The zero value is ready to use, and it is safe for concurrent use.
type InMemoryAnnouncer struct {
	mu      sync.RWMutex
	version int64
	set     bool
}

// Announce records version.
func (a *InMemoryAnnouncer) Announce(_ context.Context, version int64) error {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.version, a.set = version, true
	return nil
}

// Latest returns the last announced version, or VersionNone.
func (a *InMemoryAnnouncer) Latest() int64 {
	a.mu.RLock()
	defer a.mu.RUnlock()
	if !a.set {
		return VersionNone
	}
	return a.version
}
