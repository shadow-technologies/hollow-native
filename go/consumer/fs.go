// SPDX-License-Identifier: Apache-2.0

package consumer

import (
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/shadow-technologies/hollow-native/go/blob"
)

// FilesystemRetriever reads a Hollow blob store laid out on the filesystem
// as Java's HollowFilesystemPublisher writes it: snapshot-<v>,
// delta-<from>-<to> and reversedelta-<from>-<to>. It is Java's
// HollowFilesystemBlobRetriever.
//
// With a Fallback it is a local blob store in front of a remote one, as
// HollowConsumer.withLocalBlobStore configures: a blob found under Root is
// read from there, any other is retrieved from Fallback and saved under
// Root as it is read.
//
// The zero value of the optional fields matches Java's defaults.
type FilesystemRetriever struct {
	// Root is the directory holding the blobs.
	Root string
	// Fallback, if set, supplies blobs missing from Root.
	Fallback BlobRetriever
	// UseExistingStaleSnapshot returns the newest local snapshot before a
	// requested version without consulting Fallback when the requested one
	// is not local.
	UseExistingStaleSnapshot bool
	// MaxBlobAge, if positive, deletes local blobs older than this before
	// each lookup, as Java's existingBlobMaxAge does.
	MaxBlobAge time.Duration
}

var _ BlobRetriever = FilesystemRetriever{}

// SnapshotBlob returns snapshot-<desiredVersion> if it is local, and
// otherwise the newest local snapshot before it or the one Fallback finds.
func (r FilesystemRetriever) SnapshotBlob(ctx context.Context, desiredVersion int64) (Blob, bool, error) {
	if err := r.cleanup(blob.Snapshot); err != nil {
		return Blob{}, false, err
	}
	if r.exists(SnapshotOf(desiredVersion)) {
		return SnapshotOf(desiredVersion), true, nil
	}
	entries, err := r.list()
	if err != nil {
		return Blob{}, false, err
	}
	local, found := Blob{}, false
	for _, name := range entries {
		v, ok := parseSnapshotName(name)
		if ok && v < desiredVersion && (!found || v > local.ToVersion) {
			local, found = SnapshotOf(v), true
		}
	}
	if found && r.UseExistingStaleSnapshot {
		return local, true, nil
	}
	if r.Fallback != nil {
		remote, ok, err := r.Fallback.SnapshotBlob(ctx, desiredVersion)
		if err != nil {
			return Blob{}, false, err
		}
		if ok {
			return remote, true, nil
		}
	}
	return local, found, nil
}

// DeltaBlob returns the local delta starting at currentVersion, or the one
// Fallback finds. Of several local ones it returns the one ChooseDelta
// picks for desiredVersion. (Java's HollowFilesystemBlobRetriever takes
// whichever the directory happens to list first.)
func (r FilesystemRetriever) DeltaBlob(ctx context.Context, currentVersion, desiredVersion int64) (Blob, bool, error) {
	return r.deltaFrom(ctx, blob.Delta, currentVersion, desiredVersion)
}

// ReverseDeltaBlob returns the local reverse delta starting at
// currentVersion, or the one Fallback finds, choosing among several as
// DeltaBlob does.
func (r FilesystemRetriever) ReverseDeltaBlob(ctx context.Context, currentVersion, desiredVersion int64) (Blob, bool, error) {
	return r.deltaFrom(ctx, blob.ReverseDelta, currentVersion, desiredVersion)
}

func (r FilesystemRetriever) deltaFrom(ctx context.Context, kind blob.Kind, current, desired int64) (Blob, bool, error) {
	if err := r.cleanup(kind); err != nil {
		return Blob{}, false, err
	}
	// An exact transition always wins ChooseDelta. Check its name before
	// scanning the directory, excluding symlinks just as list does.
	if desired != VersionLatest {
		exact := Blob{Kind: kind, FromVersion: current, ToVersion: desired}
		if info, err := os.Lstat(r.path(exact)); err == nil && info.Mode().IsRegular() {
			return exact, true, nil
		}
	}
	entries, err := r.list()
	if err != nil {
		return Blob{}, false, err
	}
	var candidates []Blob
	for _, name := range entries {
		k, from, to, ok := parseDeltaName(name)
		if ok && k == kind && from == current {
			candidates = append(candidates, Blob{Kind: kind, FromVersion: from, ToVersion: to})
		}
	}
	best, found := ChooseDelta(candidates, desired)
	if found || r.Fallback == nil {
		return best, found, nil
	}
	if kind == blob.Delta {
		return r.Fallback.DeltaBlob(ctx, current, desired)
	}
	return r.Fallback.ReverseDeltaBlob(ctx, current, desired)
}

func (r FilesystemRetriever) path(b Blob) string {
	return blob.LocalPath(r.Root, b.Kind, b.FromVersion, b.ToVersion)
}

func (r FilesystemRetriever) exists(b Blob) bool {
	info, err := os.Stat(r.path(b))
	return err == nil && info.Mode().IsRegular()
}

// list returns the names of the files under Root; a missing Root is empty.
func (r FilesystemRetriever) list() ([]string, error) {
	entries, err := os.ReadDir(r.Root)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, fmt.Errorf("list blob store %s: %w", r.Root, err)
	}
	names := make([]string, 0, len(entries))
	for _, e := range entries {
		if e.Type().IsRegular() {
			names = append(names, e.Name())
		}
	}
	return names, nil
}

func (r FilesystemRetriever) cleanup(kind blob.Kind) error {
	if r.MaxBlobAge <= 0 {
		return nil
	}
	entries, err := os.ReadDir(r.Root)
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	if err != nil {
		return fmt.Errorf("list blob store %s: %w", r.Root, err)
	}
	cutoff := time.Now().Add(-r.MaxBlobAge)
	for _, e := range entries {
		if !strings.HasPrefix(e.Name(), string(kind)+"-") {
			continue
		}
		info, err := e.Info()
		if err != nil || !info.ModTime().Before(cutoff) {
			continue
		}
		if err := os.Remove(filepath.Join(r.Root, e.Name())); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return fmt.Errorf("remove expired blob: %w", err)
		}
	}
	return nil
}

// OpenBlob opens b under Root, fetching it from Fallback and saving it
// under Root first if it is not there.
func (r FilesystemRetriever) OpenBlob(ctx context.Context, b Blob) (io.ReadCloser, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	path := r.path(b)
	f, err := os.Open(path)
	if err == nil {
		return f, nil
	}
	if r.Fallback == nil || !errors.Is(err, fs.ErrNotExist) {
		return nil, err
	}
	remote, err := openBlob(ctx, r.Fallback, b)
	if err != nil {
		return nil, err
	}
	defer remote.Close()
	if err := saveFile(path, remote); err != nil {
		return nil, err
	}
	return os.Open(path)
}

// saveFile writes r to path through a temporary file, so that a reader
// never sees a partial blob.
func saveFile(path string, r io.Reader) error {
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(filepath.Dir(path), filepath.Base(path)+".*.tmp")
	if err != nil {
		return err
	}
	_, err = io.Copy(tmp, r)
	if cerr := tmp.Close(); err == nil {
		err = cerr
	}
	if err == nil {
		err = os.Rename(tmp.Name(), path)
	}
	if err != nil {
		_ = os.Remove(tmp.Name())
		return fmt.Errorf("save blob %s: %w", path, err)
	}
	return nil
}

// parseSnapshotName parses snapshot-<v>.
func parseSnapshotName(name string) (int64, bool) {
	rest, ok := strings.CutPrefix(name, string(blob.Snapshot)+"-")
	if !ok {
		return 0, false
	}
	v, err := strconv.ParseInt(rest, 10, 64)
	return v, err == nil
}

// parseDeltaName parses delta-<from>-<to> and reversedelta-<from>-<to>.
// Versions are non-negative in practice, but a negative one is accepted
// for a name written by blob.LocalName.
func parseDeltaName(name string) (blob.Kind, int64, int64, bool) {
	kind, rest, ok := strings.Cut(name, "-")
	if !ok || (kind != string(blob.Delta) && kind != string(blob.ReverseDelta)) {
		return "", 0, 0, false
	}
	// Split at the separating '-', which is not a sign: it follows a digit.
	for i := 1; i < len(rest); i++ {
		if rest[i] != '-' || rest[i-1] < '0' || rest[i-1] > '9' {
			continue
		}
		from, err1 := strconv.ParseInt(rest[:i], 10, 64)
		to, err2 := strconv.ParseInt(rest[i+1:], 10, 64)
		if err1 == nil && err2 == nil {
			return blob.Kind(kind), from, to, true
		}
		return "", 0, 0, false
	}
	return "", 0, 0, false
}
