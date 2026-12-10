// SPDX-License-Identifier: Apache-2.0

package index

import (
	"errors"
	"reflect"
	"sync"
	"sync/atomic"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// Registrar is what an index follows (ListenForDeltaUpdates): a
// *consumer.Consumer, or an api.Binding's registrar.
type Registrar = consumer.RefreshTransitionRegistrar

// follower registers an index with a consumer and records the outcome of
// the updates the consumer's refreshes trigger.
type follower struct {
	mu       sync.Mutex
	consumer Registrar
	hook     *refreshHook
	err      error
}

// refreshHook is the listener a follower registers. A hook that has been
// detached ignores the refreshes still under way.
type refreshHook struct {
	f        *follower
	update   func(at State, delta bool) error
	detached atomic.Bool
}

func (h *refreshHook) BlobLoaded(consumer.Blob) {}

func (h *refreshHook) SnapshotApplied(version int64, engine read.Engine) {
	h.run(State{Version: version, Engine: engine}, false)
}

func (h *refreshHook) DeltaApplied(_, to int64, engine read.Engine) {
	h.run(State{Version: to, Engine: engine}, true)
}

func (h *refreshHook) run(at State, delta bool) {
	if h.detached.Load() {
		return
	}
	err := h.update(at, delta)
	h.f.mu.Lock()
	if h.f.hook == h {
		h.f.err = err
	}
	h.f.mu.Unlock()
}

// listen registers update with c, replacing any earlier registration.
// Listening again to the same consumer keeps the registration.
func (f *follower) listen(c Registrar, update func(State, bool) error) error {
	if c == nil || isNilRegistrar(c) {
		return errors.New("index: consumer is nil")
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.hook != nil && sameRegistrar(f.consumer, c) {
		return nil
	}
	f.detachLocked()
	h := &refreshHook{f: f, update: update}
	c.AddRefreshTransitionListener(h)
	f.consumer, f.hook, f.err = c, h, nil
	return nil
}

// detach unregisters the index from its consumer.
func (f *follower) detach() {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.detachLocked()
	f.err = nil
}

func (f *follower) detachLocked() {
	if f.hook == nil {
		return
	}
	f.hook.detached.Store(true)
	f.consumer.RemoveRefreshTransitionListener(f.hook)
	f.consumer, f.hook = nil, nil
}

// lastError returns the error of the most recent update.
func (f *follower) lastError() error {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.err
}

// sameRegistrar compares two registrars, treating incomparable dynamic
// types as different.
func sameRegistrar(a, b Registrar) (equal bool) {
	defer func() {
		if recover() != nil {
			equal = false
		}
	}()
	return a == b
}

// isNilRegistrar reports whether c holds a nil pointer, on which the
// registration methods would fail.
func isNilRegistrar(c Registrar) bool {
	v := reflect.ValueOf(c)
	return v.Kind() == reflect.Pointer && v.IsNil()
}
