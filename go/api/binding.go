// SPDX-License-Identifier: Apache-2.0

package api

import (
	"fmt"
	"sync"
	"sync/atomic"

	"github.com/shadow-technologies/hollow-native/go/consumer"
	"github.com/shadow-technologies/hollow-native/go/read"
)

// API is what every generated API implements: the read state it reads.
type API interface {
	// Engine returns the read state the API reads.
	Engine() read.Engine
}

// Binding keeps a generated API current with a consumer: Java's
// HollowConsumer.getAPI() for a consumer built withGeneratedAPIClass.
//
// Current returns the API of the version the consumer last reached. Each
// API value reads that one version for as long as it is used, however the
// consumer moves on, so a request that takes Current once sees a consistent
// data set. Typed indexes created over a binding (NewUniqueKeyIndex,
// NewHashIndex and the generated primary-key indexes) follow the same
// versions, and return records of the API version their answer was computed
// for.
//
// A Binding is safe for concurrent use. Create it before the consumer starts
// refreshing, or between refreshes: like every consumer listener, it sees
// refreshes that start after it is registered.
type Binding[A API] struct {
	consumer *consumer.Consumer
	build    func(engine read.Engine, previous A) A
	cur      atomic.Pointer[version[A]]

	// seq is odd while a transition is being applied (indexes updating, the
	// next API being built), so that a lookup can tell whether the index it
	// read and the API it read through belong to the same version.
	seq atomic.Uint64
	// mu serialises transitions, index attachment and Close.
	mu sync.Mutex

	lmu       sync.Mutex // guards listeners
	listeners []consumer.RefreshTransitionListener

	hooks  *transitionHooks[A]
	fails  *refreshHooks[A]
	closed bool
}

type version[A API] struct {
	api A
}

// Bind binds a generated API to a consumer. build creates the API of a read
// state; previous is the API of the version before (the zero value at
// first), whose resolved types build may reuse for types that did not
// change. Generated packages wrap Bind as Bind<APIName>.
func Bind[A API](c *consumer.Consumer, build func(engine read.Engine, previous A) A) *Binding[A] {
	b := &Binding[A]{consumer: c, build: build}
	b.hooks, b.fails = &transitionHooks[A]{b: b}, &refreshHooks[A]{b: b}
	b.mu.Lock()
	defer b.mu.Unlock()
	c.AddRefreshTransitionListener(b.hooks)
	c.AddRefreshListener(b.fails)
	var zero A
	b.cur.Store(&version[A]{api: build(c.Engine(), zero)})
	return b
}

// Static returns a binding that always reads a, for indexes over a read
// state that is not driven by a consumer (or for tests).
func Static[A API](a A) *Binding[A] {
	b := &Binding[A]{}
	b.cur.Store(&version[A]{api: a})
	return b
}

// Current returns the API of the consumer's current version. It does not
// lock.
func (b *Binding[A]) Current() A { return b.cur.Load().api }

func (b *Binding[A]) static() bool { return b.consumer == nil }

// Consumer returns the bound consumer (nil for a Static binding).
func (b *Binding[A]) Consumer() *consumer.Consumer { return b.consumer }

// Close stops following the consumer. Current keeps returning the last
// version reached; indexes over the binding stop updating too.
func (b *Binding[A]) Close() {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.closed || b.consumer == nil {
		return
	}
	b.closed = true
	b.consumer.RemoveRefreshTransitionListener(b.hooks)
	b.consumer.RemoveRefreshListener(b.fails)
}

// advance moves the binding to engine: it hands the transition to the
// indexes, builds the next API and publishes it.
func (b *Binding[A]) advance(engine read.Engine, notify func(consumer.RefreshTransitionListener)) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.closed {
		return
	}
	b.seq.Add(1)
	defer b.seq.Add(1)
	for _, l := range b.snapshotListeners() {
		notify(l)
	}
	b.cur.Store(&version[A]{api: b.build(engine, b.cur.Load().api)})
}

func (b *Binding[A]) snapshotListeners() []consumer.RefreshTransitionListener {
	b.lmu.Lock()
	defer b.lmu.Unlock()
	return b.listeners
}

// resync moves the binding to the consumer's current state if it differs
// from the binding's, as after a refresh that failed part way and restored
// an earlier state without a transition event.
func (b *Binding[A]) resync() {
	engine := b.consumer.Engine()
	if sameEngine(engine, b.Current().Engine()) {
		return
	}
	version := b.consumer.Version()
	b.advance(engine, func(l consumer.RefreshTransitionListener) { l.SnapshotApplied(version, engine) })
}

// sameEngine reports whether two engines hold the same type states.
func sameEngine(a, b read.Engine) bool {
	if len(a.Types) != len(b.Types) {
		return false
	}
	for i := range a.Types {
		x, y := &a.Types[i], &b.Types[i]
		if x.Object != y.Object || x.List != y.List || x.Set != y.Set || x.Map != y.Map {
			return false
		}
	}
	return true
}

// lookup runs fn, which reads an index over the binding, and returns the API
// version the index answered for: fn is repeated until it ran entirely
// between two transitions. A lookup that collides with a transition waits for
// it to finish.
func (b *Binding[A]) lookup(fn func()) A {
	for {
		s := b.seq.Load()
		if s&1 == 0 {
			a := b.cur.Load().api
			fn()
			if b.seq.Load() == s {
				return a
			}
		}
		b.mu.Lock()
		//lint:ignore SA2001 waiting for the transition in progress to finish
		b.mu.Unlock()
	}
}

// attach runs fn with the binding's current engine, holding off transitions
// until it returns, so that an index built in fn and registered through
// registrar starts at exactly the binding's version.
func (b *Binding[A]) attach(fn func(engine read.Engine, registrar Registrar) error) error {
	b.mu.Lock()
	defer b.mu.Unlock()
	return fn(b.cur.Load().api.Engine(), registrar[A]{b})
}

// Registrar is what the ListenForDeltaUpdates methods of package index
// (index.UniqueKey.ListenForDeltaUpdates, index.HashIndex.ListenForDeltaUpdates)
// register their listener with: a consumer, or a Binding's registrar (which
// keeps the index on the binding's versions).
type Registrar = consumer.RefreshTransitionRegistrar

// registrar forwards the binding's transitions to index listeners.
type registrar[A API] struct{ b *Binding[A] }

func (r registrar[A]) AddRefreshTransitionListener(l consumer.RefreshTransitionListener) {
	if l == nil {
		return
	}
	r.b.lmu.Lock()
	defer r.b.lmu.Unlock()
	r.b.listeners = append(r.b.listeners[:len(r.b.listeners):len(r.b.listeners)], l)
}

func (r registrar[A]) RemoveRefreshTransitionListener(l consumer.RefreshTransitionListener) {
	r.b.lmu.Lock()
	defer r.b.lmu.Unlock()
	kept := make([]consumer.RefreshTransitionListener, 0, len(r.b.listeners))
	for _, x := range r.b.listeners {
		if !sameListener(x, l) {
			kept = append(kept, x)
		}
	}
	r.b.listeners = kept
}

func sameListener(a, b any) (equal bool) {
	defer func() {
		if recover() != nil {
			equal = false
		}
	}()
	return a == b
}

// transitionHooks receives the consumer's transitions for a binding.
type transitionHooks[A API] struct{ b *Binding[A] }

func (l *transitionHooks[A]) BlobLoaded(b consumer.Blob) {
	for _, x := range l.b.snapshotListeners() {
		x.BlobLoaded(b)
	}
}

func (l *transitionHooks[A]) SnapshotApplied(version int64, engine read.Engine) {
	l.b.advance(engine, func(x consumer.RefreshTransitionListener) { x.SnapshotApplied(version, engine) })
}

func (l *transitionHooks[A]) DeltaApplied(from, to int64, engine read.Engine) {
	l.b.advance(engine, func(x consumer.RefreshTransitionListener) { x.DeltaApplied(from, to, engine) })
}

// refreshHooks resynchronises a binding with the state a failed refresh left
// the consumer in: a refresh that fails part way restores the earlier state
// without a transition event.
type refreshHooks[A API] struct {
	consumer.BaseRefreshListener
	b *Binding[A]
}

func (l *refreshHooks[A]) RefreshFailed(int64, int64, int64, error) { l.b.resync() }

// IndexOutOfRange is the panic value of a generated list's Get for an index
// outside the list.
func IndexOutOfRange(i, length int) error {
	return fmt.Errorf("hollow list index out of range [%d] with length %d", i, length)
}
