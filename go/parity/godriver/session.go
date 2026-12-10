// SPDX-License-Identifier: Apache-2.0

package godriver

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// noConsumerVersion marks a session that has only used reader-level steps.
const noConsumerVersion = math.MinInt64

// session is a consumer-side session over a blob directory, driven by the
// protocol's steps (snapshot:, delta:, reversedelta:, refresh:).
type session struct {
	blobs     string
	filter    *read.Filter
	engine    read.Engine
	loaded    bool
	consumer  *consumer.Consumer
	consumerV int64
	// transitions lists the blob transitions of the latest refresh step.
	transitions []string
	// lastWasRefresh tells whether the latest step went through the
	// consumer.
	lastWasRefresh bool
	// onConsumer, if set, is called with the consumer when it is created,
	// before its first refresh.
	onConsumer func(*consumer.Consumer)
}

// The session records each transition the consumer makes while refreshing.
func (s *session) BlobLoaded(consumer.Blob) {}

func (s *session) SnapshotApplied(version int64, _ read.Engine) {
	s.transitions = append(s.transitions, fmt.Sprintf("snapshot:%d", version))
}

func (s *session) DeltaApplied(_, to int64, _ read.Engine) {
	s.transitions = append(s.transitions, fmt.Sprintf("delta:%d", to))
}

func newSession(blobs, filterPath string) (*session, error) {
	s := &session{blobs: blobs, consumerV: noConsumerVersion}
	if filterPath != "" {
		filter, err := loadFilter(filterPath)
		if err != nil {
			return nil, err
		}
		s.filter = &filter
	}
	return s, nil
}

func (s *session) apply(step string) error {
	kind, arg, ok := strings.Cut(step, ":")
	if !ok {
		return fmt.Errorf("malformed step %q", step)
	}
	s.lastWasRefresh = kind == "refresh"
	switch kind {
	case "snapshot":
		f, err := os.Open(filepath.Join(s.blobs, "snapshot-"+arg))
		if err != nil {
			return err
		}
		defer f.Close()
		r := bufio.NewReaderSize(f, 1<<16)
		var engine read.Engine
		if s.filter != nil {
			engine, err = read.ReadSnapshotWithFilter(r, *s.filter)
		} else {
			engine, err = read.ReadSnapshot(r)
		}
		if err != nil {
			return err
		}
		s.engine, s.loaded = engine, true
		return nil
	case "delta", "reversedelta":
		if !s.loaded {
			return fmt.Errorf("%s step before any snapshot", kind)
		}
		f, err := os.Open(filepath.Join(s.blobs, kind+"-"+arg))
		if err != nil {
			return err
		}
		defer f.Close()
		return s.engine.ApplyDelta(bufio.NewReaderSize(f, 1<<16))
	case "refresh":
		version, err := strconv.ParseInt(arg, 10, 64)
		if err != nil {
			return err
		}
		if s.consumer == nil {
			opts := []consumer.Option{consumer.WithRefreshTransitionListener(s)}
			if s.filter != nil {
				opts = append(opts, consumer.WithTypeFilter(*s.filter))
			}
			c, err := consumer.New(consumer.FilesystemRetriever{Root: s.blobs}, opts...)
			if err != nil {
				return err
			}
			s.consumer = c
			if s.onConsumer != nil {
				s.onConsumer(c)
			}
		}
		s.transitions = nil
		if err := s.consumer.RefreshTo(context.Background(), version); err != nil {
			return err
		}
		s.engine, s.loaded = s.consumer.Engine(), true
		s.consumerV = s.consumer.Version()
		return nil
	}
	return fmt.Errorf("unknown step %q", step)
}

// loadFilter builds a type filter from the protocol's ordered rule list.
func loadFilter(path string) (read.Filter, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return read.Filter{}, err
	}
	var spec struct {
		Rules []struct {
			Op    string `json:"op"`
			Type  string `json:"type"`
			Field string `json:"field"`
		} `json:"rules"`
	}
	if err := json.Unmarshal(data, &spec); err != nil {
		return read.Filter{}, err
	}
	b := read.NewTypeFilter()
	for _, rule := range spec.Rules {
		field := rule.Field != ""
		switch rule.Op {
		case "includeAll":
			b.IncludeAll()
		case "excludeAll":
			b.ExcludeAll()
		case "include":
			if field {
				b.IncludeField(rule.Type, rule.Field)
			} else {
				b.Include(rule.Type)
			}
		case "includeRecursive":
			if field {
				b.IncludeFieldRecursive(rule.Type, rule.Field)
			} else {
				b.IncludeRecursive(rule.Type)
			}
		case "exclude":
			if field {
				b.ExcludeField(rule.Type, rule.Field)
			} else {
				b.Exclude(rule.Type)
			}
		case "excludeRecursive":
			if field {
				b.ExcludeFieldRecursive(rule.Type, rule.Field)
			} else {
				b.ExcludeRecursive(rule.Type)
			}
		default:
			return read.Filter{}, fmt.Errorf("unknown filter op %q", rule.Op)
		}
	}
	return b.Build(), nil
}
