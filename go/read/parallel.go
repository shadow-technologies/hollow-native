// SPDX-License-Identifier: Apache-2.0

package read

import (
	"runtime"
	"sync"
)

// minParallelRecords is the size of a unit of delta work (records of a
// shard) below which handing it to another goroutine costs more than it
// saves.
const minParallelRecords = 4096

// workGroup runs independent pieces of work, each on a new goroutine while
// one of a fixed number of tokens is free and on the caller's goroutine
// otherwise. Because a submission never waits for a token, work may submit
// further work and wait for it without deadlocking. The zero of tokens (a
// nil channel) runs everything on the caller's goroutine.
type workGroup struct {
	tokens chan struct{}
	wg     sync.WaitGroup
	mu     sync.Mutex
	panic  any
}

// newWorkGroup returns a group that runs work on up to GOMAXPROCS
// goroutines, the caller's included.
func newWorkGroup() *workGroup {
	g := &workGroup{}
	if n := runtime.GOMAXPROCS(0) - 1; n > 0 {
		g.tokens = make(chan struct{}, n)
	}
	return g
}

// sub returns a group that shares g's tokens but is waited for separately.
func (g *workGroup) sub() *workGroup { return &workGroup{tokens: g.tokens} }

// do runs f, on another goroutine when records is large enough and a token
// is free.
func (g *workGroup) do(records int64, f func()) {
	if g.tokens == nil || records < minParallelRecords {
		f()
		return
	}
	select {
	case g.tokens <- struct{}{}:
	default:
		f()
		return
	}
	g.wg.Add(1)
	go func() {
		defer func() {
			if r := recover(); r != nil {
				g.mu.Lock()
				if g.panic == nil {
					g.panic = r
				}
				g.mu.Unlock()
			}
			<-g.tokens
			g.wg.Done()
		}()
		f()
	}()
}

// wait waits for the work started by do and re-raises, on the caller's
// goroutine, the first panic any of it raised.
func (g *workGroup) wait() {
	g.wg.Wait()
	if g.panic != nil {
		panic(g.panic)
	}
}
