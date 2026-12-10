// SPDX-License-Identifier: Apache-2.0

package blob

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strconv"
	"strings"
)

// AnnouncementFile is the file in which Hollow's filesystem announcer
// records the announced version (Java's
// HollowFilesystemAnnouncer.ANNOUNCEMENT_FILENAME). The producer's
// FilesystemAnnouncer writes it with [WriteAnnouncement], and the consumer's
// FilesystemAnnouncementWatcher reads it with [ReadAnnouncement].
const AnnouncementFile = "announced.version"

// ReadAnnouncement returns the version announced in dir, or false if
// nothing has been announced there. It reads the decimal version on the
// file's first line, as Java's HollowFilesystemAnnouncementWatcher does,
// and returns an error when that line is not a version.
func ReadAnnouncement(dir string) (int64, bool, error) {
	data, err := os.ReadFile(filepath.Join(dir, AnnouncementFile))
	if errors.Is(err, fs.ErrNotExist) {
		return 0, false, nil
	}
	if err != nil {
		return 0, false, fmt.Errorf("read announcement %s: %w", filepath.Join(dir, AnnouncementFile), err)
	}
	line, _, _ := strings.Cut(string(data), "\n")
	version, err := strconv.ParseInt(strings.TrimSpace(line), 10, 64)
	if err != nil {
		return 0, false, fmt.Errorf("read announcement %s: %w", filepath.Join(dir, AnnouncementFile), err)
	}
	return version, true, nil
}

// WriteAnnouncement announces version in dir as Java's
// HollowFilesystemAnnouncer does: the decimal version, written to a
// temporary file and moved over [AnnouncementFile], so that a reader sees
// the previous announcement or the new one, never a partial file. dir must
// exist. Most programs announce through the producer's FilesystemAnnouncer,
// which calls this.
func WriteAnnouncement(dir string, version int64) error {
	path := filepath.Join(dir, AnnouncementFile)
	tmp := path + ".tmp"
	if err := os.WriteFile(tmp, []byte(strconv.FormatInt(version, 10)), 0o644); err != nil {
		return fmt.Errorf("write announcement %s: %w", tmp, err)
	}
	if err := os.Rename(tmp, path); err != nil {
		return fmt.Errorf("write announcement %s: %w", path, err)
	}
	return nil
}
