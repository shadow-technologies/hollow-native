// SPDX-License-Identifier: Apache-2.0

package producer

import (
	"context"
	"errors"
	"fmt"
	"io"
	"math"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/shadow-technologies/hollow-native/go/blob"
	"github.com/shadow-technologies/hollow-native/go/consumer"
	hollowenc "github.com/shadow-technologies/hollow-native/go/internal/encoding"
	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/schema"
	"github.com/shadow-technologies/hollow-native/go/write"
)

// VersionNone is "no version" (HollowConstants.VERSION_NONE): what
// LastVersion returns before any state is announced or restored, and what
// RunCompactionCycle returns when there is nothing to compact.
const VersionNone int64 = math.MinInt64

// Header tags the producer writes into the blobs of every state it
// publishes, with the names Java's HollowStateEngine and HollowProducer
// use. Consumers read them from the header of the state they hold
// ([github.com/shadow-technologies/hollow-native/go/read.Engine] Header).
const (
	// HeaderTagCycleStart holds the time the cycle started, in
	// milliseconds since the Unix epoch.
	HeaderTagCycleStart = "hollow.metric.cycle.start"
	// HeaderTagSchemaHash holds a hash of the data model's schemas.
	HeaderTagSchemaHash = "hollow.schema.hash"
	// HeaderTagSchemaChange is "true" in the first state whose data model
	// differs from the previous state's, and absent otherwise.
	HeaderTagSchemaChange = "hollow.schema.changedFromPriorVersion"
	// HeaderTagToVersion holds the version of the state, in decimal.
	HeaderTagToVersion = "hollow.blob.to.version"
	// HeaderTagDeltaChainCounter counts the states of the delta chain, from
	// 1 for the state that starts it.
	HeaderTagDeltaChainCounter = "hollow.delta.chain.version.counter"
	// HeaderTagPartitionedOrdinalMap is always "false": Java writes it to
	// say whether its partitioned ordinal map was used.
	HeaderTagPartitionedOrdinalMap = "hollow.partitioned.ordinal.map"
	// HeaderTagTypeReshardingInvoked lists the types a cycle resharded; see
	// [WithTypeResharding].
	HeaderTagTypeReshardingInvoked = write.HeaderTagTypeReshardingInvoked
)

// DefaultTargetMaxTypeShardSize is the shard size target of a producer, as
// in Java's HollowProducer.
const DefaultTargetMaxTypeShardSize = 16 << 20

// VersionMinter mints the version of each cycle (HollowProducer.VersionMinter).
// Versions must increase.
type VersionMinter interface {
	// Mint returns the version of the next cycle, greater than every
	// version minted before.
	Mint() int64
}

// VersionMinterFunc adapts a function to VersionMinter.
type VersionMinterFunc func() int64

// Mint calls f.
func (f VersionMinterFunc) Mint() int64 { return f() }

var versionCounter atomic.Int64

// VersionMinterWithCounter is the default minter (Java's
// VersionMinterWithCounter): the UTC time as yyyyMMddHHmmss followed by a
// three-digit counter.
type VersionMinterWithCounter struct{}

// Mint returns a new version.
func (VersionMinterWithCounter) Mint() int64 {
	stamp := time.Now().UTC().Format("20060102150405")
	v, _ := strconv.ParseInt(fmt.Sprintf("%s%03d", stamp, versionCounter.Add(1)%1000), 10, 64)
	return v
}

// ReadState is a state the producer published (or restored), as a read
// engine (HollowProducer.ReadState). The producer keeps using the engine
// for later cycles: a validator or listener must not keep it, or modify
// it, beyond its callback.
type ReadState struct {
	// Version is the state's version.
	Version int64
	// Engine holds the state's records.
	Engine *read.Engine

	// previous is the state the cycle's delta was applied to, while the
	// cycle that produced this state runs; nil when the state was read
	// from a snapshot only.
	previous *read.Engine
}

// PopulatedOrdinals returns the ordinals of typeName's records in the
// state (Java's HollowTypeReadState.getPopulatedOrdinals). It is nil when
// the state has no such type, and must not be modified.
func (s *ReadState) PopulatedOrdinals(typeName string) read.OrdinalSet {
	if s == nil || s.Engine == nil {
		return nil
	}
	return populatedWords(*s.Engine, typeName)
}

// PreviousOrdinals returns the ordinals typeName's records had before the
// cycle that produced this state, as PopulatedOrdinals does (Java's
// HollowTypeReadState.getPreviousOrdinals): those of the previous cycle's
// state when the cycle continued a delta chain, and none when the state was
// read from a snapshot alone (a new delta chain, or a schema change with
// the integrity check disabled). It is available to the validators and
// listeners of the cycle that produced the state, until the cycle
// completes; afterwards it is nil.
func (s *ReadState) PreviousOrdinals(typeName string) read.OrdinalSet {
	if s == nil || s.previous == nil {
		return nil
	}
	return populatedWords(*s.previous, typeName)
}

// Previous returns the state PreviousOrdinals describes: the previous
// cycle's records, including the earlier versions of the records this
// cycle removed or modified, which Java's engine keeps until the next
// delta. ok is false when there is none (see PreviousOrdinals).
func (s *ReadState) Previous() (state *read.Engine, ok bool) {
	if s == nil || s.previous == nil {
		return nil, false
	}
	return s.previous, true
}

func populatedWords(e read.Engine, typeName string) read.OrdinalSet {
	t, _ := e.Type(typeName)
	return t.PopulatedOrdinals()
}

// WriteState is what a populate callback adds the new state's records to
// (HollowProducer.WriteState).
//
// Add, and the engine's add methods (see write.Engine), are safe for
// concurrent use: a populate callback may fan the work out to any number of
// goroutines, which must all have finished adding when it returns.
type WriteState struct {
	engine  *write.Engine
	version int64
	prior   *ReadState
}

// Add adds a struct and everything it references, mapped as
// write.AddStruct does, and returns its ordinal.
func (s *WriteState) Add(value any) (int32, error) {
	return write.AddStruct(s.engine, value)
}

// Engine returns the write engine records are added to.
func (s *WriteState) Engine() *write.Engine { return s.engine }

// Version returns the version this cycle produces.
func (s *WriteState) Version() int64 { return s.version }

// PriorState returns the state of the previous cycle, nil if there is none.
func (s *WriteState) PriorState() *ReadState { return s.prior }

// Producer runs Hollow producer cycles (Java's HollowProducer): each cycle
// populates the write engine with the complete new state and, if it differs
// from the previous one, publishes it, checks its integrity, validates it
// and announces it.
//
// Cycles run one at a time; a Producer is safe to call from several
// goroutines, which then take turns.
type Producer struct {
	mu sync.Mutex

	engine    *write.Engine
	publisher Publisher
	announcer Announcer
	stager    BlobStager
	minter    VersionMinter

	listenersMu    sync.Mutex
	listeners      listeners
	collector      MetricsCollector
	compressor     blob.Compressor
	skipValidation func() bool

	numStatesBetweenSnapshots  int
	numStatesUntilNextSnapshot int
	integrityCheck             bool

	current        *ReadState
	lastSuccessful int64
	metrics        Metrics
}

// Option configures a Producer.
type Option func(*Producer) error

// New returns a producer publishing through publisher, configured by opts.
// Without options it stages blobs in files of the system's temporary
// directory, checks the integrity of every state, publishes a snapshot every
// cycle, mints versions with [VersionMinterWithCounter], shards types to
// [DefaultTargetMaxTypeShardSize], and announces nothing. It returns an
// error for a nil publisher, for an option that fails, and for type
// resharding without the integrity check.
func New(publisher Publisher, opts ...Option) (*Producer, error) {
	if publisher == nil {
		return nil, errors.New("producer: a publisher is required")
	}
	p := &Producer{
		publisher:      publisher,
		integrityCheck: true,
		stager:         NewFilesystemBlobStager(""),
		minter:         VersionMinterWithCounter{},
		engine:         write.New(),
		lastSuccessful: VersionNone,
		metrics:        Metrics{LastAnnouncedVersion: VersionNone},
	}
	p.engine.SetTargetMaxTypeShardSize(DefaultTargetMaxTypeShardSize)
	for _, opt := range opts {
		if err := opt(p); err != nil {
			return nil, err
		}
	}
	if p.engine.TypeResharding() && !p.integrityCheck {
		return nil, errors.New("producer: type resharding requires the integrity check to be enabled")
	}
	return p, nil
}

// WithAnnouncer announces each produced version.
func WithAnnouncer(announcer Announcer) Option {
	return func(p *Producer) error { p.announcer = announcer; return nil }
}

// WithValidator adds validators, run in order on each produced state before
// it is announced. Every validator runs; the cycle fails if any fails.
// Validators are listeners (as Java's ValidatorListener is): WithValidator
// is WithListener for validators, and a validator receives the events of
// the other listener interfaces it implements.
func WithValidator(validators ...Validator) Option {
	return func(p *Producer) error {
		for _, v := range validators {
			if v == nil {
				return errors.New("producer: nil validator")
			}
			if err := p.AddListener(v); err != nil {
				return err
			}
		}
		return nil
	}
}

// WithListener adds listeners; each must implement at least one of the
// listener interfaces (CycleListener, PublishListener, ...).
func WithListener(listeners ...any) Option {
	return func(p *Producer) error {
		for _, l := range listeners {
			if err := p.AddListener(l); err != nil {
				return err
			}
		}
		return nil
	}
}

// WithVersionMinter sets how cycle versions are minted (default
// VersionMinterWithCounter).
func WithVersionMinter(minter VersionMinter) Option {
	return func(p *Producer) error {
		if minter == nil {
			return errors.New("producer: nil version minter")
		}
		p.minter = minter
		return nil
	}
}

// WithNumStatesBetweenSnapshots publishes a snapshot only every states+1
// cycles of a delta chain, and deltas in between (default 0: a snapshot
// every cycle).
func WithNumStatesBetweenSnapshots(states int) Option {
	return func(p *Producer) error {
		if states < 0 {
			return fmt.Errorf("producer: negative number of states between snapshots %d", states)
		}
		p.numStatesBetweenSnapshots = states
		return nil
	}
}

// WithTargetMaxTypeShardSize sets the shard size target types without a
// fixed shard count are sharded to (default 16 MiB, as Java's producer).
func WithTargetMaxTypeShardSize(bytes int64) Option {
	return func(p *Producer) error {
		if bytes <= 0 {
			return fmt.Errorf("producer: target max type shard size must be positive, got %d", bytes)
		}
		p.engine.SetTargetMaxTypeShardSize(bytes)
		return nil
	}
}

// WithTypeResharding lets the producer change a type's shard count from
// one cycle to the next as the type grows or shrinks, keeping its shards
// near the target shard size (HollowProducer.Builder.withTypeResharding,
// experimental). A cycle at most doubles or halves a type's shard count;
// its snapshot and delta carry the new count, its reverse delta the old
// one, and its header tags name the resharded types under
// HeaderTagTypeReshardingInvoked. This overrides shard counts fixed in the
// data model, as in Java. Consumers of the chain must support resharded
// deltas. It requires the integrity check: New fails when it is disabled.
func WithTypeResharding(enabled bool) Option {
	return func(p *Producer) error { p.engine.SetTypeResharding(enabled); return nil }
}

// WithIntegrityCheck turns the integrity check on (the default) or off. The
// check reads the produced snapshot back, applies the delta to the previous
// state and the reverse delta to the new one, and fails the cycle unless
// the checksums match. The checksums are computed concurrently, per type.
// A list, set or map present in both states must keep the same schema,
// including any hash key, or the cycle fails with [ErrIntegrityCheck].
func WithIntegrityCheck(enabled bool) Option {
	return func(p *Producer) error { p.integrityCheck = enabled; return nil }
}

// WithSkipValidation consults skip at every cycle; when it returns true the
// cycle skips its validation stage entirely: no validator runs and no
// validation event is reported (HollowProducer.Builder.withSkipValidation).
func WithSkipValidation(skip func() bool) Option {
	return func(p *Producer) error { p.skipValidation = skip; return nil }
}

// WithBlobStager sets where a cycle's blobs are kept before publishing
// (default: files in the system's temporary directory).
func WithBlobStager(stager BlobStager) Option {
	return func(p *Producer) error {
		if stager == nil {
			return errors.New("producer: nil blob stager")
		}
		p.stager = stager
		return nil
	}
}

// WithBlobStagingDir stages blobs as files in dir.
func WithBlobStagingDir(dir string) Option {
	return WithBlobStager(NewFilesystemBlobStager(dir))
}

// WithBlobCompressor compresses every blob the producer publishes with
// compressor (Java's withBlobCompressor); consumers must decompress them
// with the same one (consumer.WithBlobCompressor). The producer's own
// integrity check reads the staged blobs through it as well.
func WithBlobCompressor(compressor blob.Compressor) Option {
	return func(p *Producer) error {
		if compressor == nil {
			return errors.New("producer: nil blob compressor")
		}
		p.compressor = compressor
		return nil
	}
}

// WithMetricsCollector passes the producer's metrics to collector after
// every cycle.
func WithMetricsCollector(collector MetricsCollector) Option {
	return func(p *Producer) error { p.collector = collector; return nil }
}

// AddListener adds a listener; it must implement at least one listener
// interface. Adding a listener already added does nothing.
func (p *Producer) AddListener(listener any) error {
	if !isListener(listener) {
		return fmt.Errorf("producer: %T implements no producer listener interface", listener)
	}
	p.listenersMu.Lock()
	defer p.listenersMu.Unlock()
	for _, l := range p.listeners {
		if sameListener(l, listener) {
			return nil
		}
	}
	p.listeners = append(p.listeners, listener)
	return nil
}

// RemoveListener removes a listener added before.
func (p *Producer) RemoveListener(listener any) {
	p.listenersMu.Lock()
	defer p.listenersMu.Unlock()
	p.listeners = slices.DeleteFunc(p.listeners, func(l any) bool { return sameListener(l, listener) })
}

func (p *Producer) listenerSnapshot() listeners {
	p.listenersMu.Lock()
	defer p.listenersMu.Unlock()
	return slices.Clone(p.listeners)
}

// WriteEngine returns the producer's write engine, for registering types
// (with fixed shard counts, for example) and setting header tags.
func (p *Producer) WriteEngine() *write.Engine {
	return p.engine
}

// InitializeDataModel registers the types of the data model, so that a
// restore covers them and empty types are published.
func (p *Producer) InitializeDataModel(schemas ...schema.Schema) error {
	start := time.Now()
	for _, s := range schemas {
		if err := p.engine.AddType(s); err != nil {
			return fmt.Errorf("initialize data model: %w", err)
		}
	}
	elapsed := time.Since(start)
	p.listenerSnapshot().fire(func(l any) {
		if dl, ok := l.(DataModelInitializationListener); ok {
			dl.OnProducerInit(elapsed)
		}
	})
	return nil
}

// InitializeDataModelFromStructs registers the types the given structs map
// to (see write.StructSchemas), with the shard counts they pin, as Java's
// initializeDataModel(Class...). The structs are mapped together, so two of
// them mapping different schemas to one type name is an error. A prototype
// may be a nil pointer to the struct.
func (p *Producer) InitializeDataModelFromStructs(prototypes ...any) error {
	start := time.Now()
	if err := write.RegisterStructTypes(p.engine, prototypes...); err != nil {
		return fmt.Errorf("initialize data model: %w", err)
	}
	elapsed := time.Since(start)
	p.listenerSnapshot().fire(func(l any) {
		if dl, ok := l.(DataModelInitializationListener); ok {
			dl.OnProducerInit(elapsed)
		}
	})
	return nil
}

// ReadState returns the state of the last announced (or restored) version,
// nil if there is none.
func (p *Producer) ReadState() *ReadState {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.current
}

// LastVersion returns the version of the last successful cycle that
// published, or the restored version, or VersionNone.
func (p *Producer) LastVersion() int64 {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.lastSuccessful
}

// Metrics returns the producer's metrics.
func (p *Producer) Metrics() Metrics {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.metrics
}

// Restore continues the delta chain of the published version, as Java's
// HollowProducer.restore(version, blobRetriever) does: it loads that
// version's state through a consumer reading retriever (the nearest
// snapshot at or before version, followed by deltas, so it works when
// snapshots are not published every cycle) and restores it as RestoreState
// does. It fails unless the blob store reaches version itself (Java restores
// whatever version below it the store reaches). VersionNone restores
// nothing, as in Java. The listeners' RestoreStatus reports the outcome.
func (p *Producer) Restore(ctx context.Context, version int64, retriever consumer.BlobRetriever) error {
	if version == VersionNone {
		return nil
	}
	if retriever == nil {
		return errors.New("producer: restore needs a blob retriever")
	}
	return p.restore(version, func() (*read.Engine, int64, error) {
		var opts []consumer.Option
		if p.compressor != nil {
			opts = append(opts, consumer.WithBlobCompressor(p.compressor))
		}
		c, err := consumer.New(retriever, opts...)
		if err != nil {
			return nil, VersionNone, err
		}
		if err := c.RefreshTo(ctx, version); err != nil {
			return nil, c.Version(), err
		}
		if c.Version() != version {
			return nil, c.Version(), fmt.Errorf("the blob store does not reach version %d (the nearest version below it is %d)", version, c.Version())
		}
		state := c.Engine()
		return &state, version, nil
	})
}

// RestoreState continues the delta chain of a published state that the
// caller loaded: the write engine takes it as its previous state, so the
// next cycle publishes a delta from version. Restore loads the state from
// a blob store instead.
//
// The state may be a consumer's (consumer.Consumer.Engine): the producer
// never modifies the type states of an engine it is given (a delta applied
// by the integrity check builds new ones, as a consumer's does), so the
// consumer keeps reading, and refreshing, its own state unchanged. It must
// be the whole published state: the state of a consumer that reads with a
// type filter is refused, with an error wrapping [write.ErrFilteredState].
//
// Restoring replaces the write engine (with the same data model, shard
// counts and header tags), so call WriteEngine again afterwards. Types of
// the data model (InitializeDataModel) are restored; types of the state the
// data model does not have are restored as well when a type of the data
// model references them, and are otherwise dropped. When no data model was
// initialized, every type of the state is restored.
func (p *Producer) RestoreState(version int64, state *read.Engine) error {
	if state == nil {
		return errors.New("producer: restore needs a read state")
	}
	return p.restore(version, func() (*read.Engine, int64, error) { return state, version, nil })
}

// restore loads a state with load and restores it, reporting to the
// restore listeners.
func (p *Producer) restore(version int64, load func() (*read.Engine, int64, error)) (err error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	ls := p.listenerSnapshot()
	ls.fire(func(l any) {
		if rl, ok := l.(RestoreListener); ok {
			rl.OnProducerRestoreStart(version)
		}
	})
	start := time.Now()
	reached := VersionNone
	defer func() {
		status := RestoreStatus{DesiredVersion: version, ReachedVersion: reached, Err: err, Elapsed: time.Since(start)}
		ls.fire(func(l any) {
			if rl, ok := l.(RestoreListener); ok {
				rl.OnProducerRestoreComplete(status)
			}
		})
	}()
	state, reached, err := load()
	if err != nil {
		return fmt.Errorf("producer: restore version %d: %w", version, err)
	}
	engine := write.New()
	engine.SetTargetMaxTypeShardSize(p.engine.TargetMaxTypeShardSize())
	engine.SetTypeResharding(p.engine.TypeResharding())
	for _, s := range restoredSchemas(p.engine, state) {
		var err error
		if n := p.engine.NumShards(s.Name); n > 0 && p.engine.ShardsPinned(s.Name) {
			err = engine.AddTypeWithShards(s, n)
		} else {
			err = engine.AddType(s)
		}
		if err != nil {
			return fmt.Errorf("restore version %d: %w", version, err)
		}
	}
	engine.SetHeaderTags(p.engine.HeaderTags())
	if err := engine.RestoreFrom(*state); err != nil {
		return fmt.Errorf("restore version %d: %w", version, err)
	}
	p.engine = engine
	p.current = &ReadState{Version: version, Engine: state}
	p.lastSuccessful = version
	return nil
}

// restoredSchemas returns the schemas a restore registers: the data model,
// plus types of the state that the data model's types reference
// (transitively) but the data model lacks; every type of the state when
// the data model is empty.
func restoredSchemas(model *write.Engine, state *read.Engine) []schema.Schema {
	schemas := model.Schemas()
	if len(schemas) == 0 {
		out := make([]schema.Schema, len(state.Types))
		for i, t := range state.Types {
			out[i] = t.Schema
		}
		return out
	}
	have := map[string]bool{}
	for _, s := range schemas {
		have[s.Name] = true
	}
	for i := 0; i < len(schemas); i++ {
		for _, dep := range references(schemas[i]) {
			if have[dep] {
				continue
			}
			if t, ok := state.Type(dep); ok {
				have[dep] = true
				schemas = append(schemas, t.Schema)
			}
		}
	}
	return schemas
}

func references(s schema.Schema) []string {
	switch s.Kind {
	case schema.ObjectKind:
		var out []string
		for _, f := range s.Fields {
			if f.Type == schema.Reference {
				out = append(out, f.ReferencedType)
			}
		}
		return out
	case schema.ListKind, schema.SetKind:
		return []string{s.Element}
	case schema.MapKind:
		return []string{s.Key, s.Value}
	}
	return nil
}

// RunCycle runs a cycle: it mints a version, has populate add the complete
// new state, and publishes, checks, validates and announces it when it
// differs from the previous state. It returns the version of the last
// successful cycle that published: the new version, or the previous one
// (VersionNone if there is none) when the state did not change. A failed
// cycle returns VersionNone and the error of the stage that failed: the
// populate callback's error, a [*ValidationStatusError], an error wrapping
// [ErrIntegrityCheck], or the publisher's or announcer's error. It leaves
// the producer at the state it had before, so the next cycle continues the
// delta chain from there.
//
// populate must add every record of the new state, from any number of
// goroutines that have all finished when it returns; see [WriteState].
// Cycles run one at a time: a call waits for a cycle running in another
// goroutine to finish.
func (p *Producer) RunCycle(ctx context.Context, populate func(*WriteState) error) (int64, error) {
	if populate == nil {
		return VersionNone, errors.New("producer: populate callback is required")
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.runCycle(ctx, func(_ listeners, s *WriteState) error { return populate(s) })
}

// RunCompactionCycle runs a cycle that publishes the same data with the
// ordinal holes of the types config selects filled
// (HollowProducer.runCompactionCycle; see write.Compactor). It returns
// VersionNone, and runs no cycle, when there is no previous state or
// nothing to compact. Converging may take several compaction cycles.
func (p *Producer) RunCompactionCycle(ctx context.Context, config write.CompactionConfig) (int64, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.current == nil {
		return VersionNone, nil
	}
	// The write engine still holds the last cycle as its current state; the
	// compactor plans against the previous one, so start the cycle now.
	p.engine.PrepareForNextCycle()
	compactor, err := write.NewCompactor(p.engine, p.current.Engine, config)
	if err != nil {
		return VersionNone, err
	}
	if !compactor.NeedsCompaction() {
		return VersionNone, nil
	}
	return p.runCycle(ctx, func(_ listeners, _ *WriteState) error {
		_, err := compactor.Compact()
		return err
	})
}

type populateFunc func(ls listeners, s *WriteState) error

// runCycle runs a cycle; p.mu must be held.
func (p *Producer) runCycle(ctx context.Context, populate populateFunc) (int64, error) {
	ls := p.listenerSnapshot()
	version := p.minter.Mint()
	if p.current == nil {
		ls.fire(func(l any) {
			if cl, ok := l.(CycleListener); ok {
				cl.OnNewDeltaChain(version)
			}
		})
	}
	ls.fire(func(l any) {
		if cl, ok := l.(CycleListener); ok {
			cl.OnCycleStart(version)
		}
	})
	start := time.Now()
	published, err := p.cycle(ctx, ls, version, populate)
	status := Status{Version: version, Err: err, Elapsed: time.Since(start), ReadState: p.current}
	ls.fire(func(l any) {
		if cl, ok := l.(CycleListener); ok {
			cl.OnCycleComplete(status)
		}
	})
	if p.current != nil {
		// Release the previous state's records once the cycle is over.
		p.current.previous = nil
	}
	p.updateMetrics(err, published)
	if err != nil {
		return VersionNone, err
	}
	return p.lastSuccessful, nil
}

func (p *Producer) updateMetrics(err error, published bool) {
	p.metrics.CyclesCompleted++
	if err != nil {
		p.metrics.CyclesFailed++
	} else {
		p.metrics.CyclesSucceeded++
		p.metrics.LastCycleSuccess = time.Now()
		if published {
			p.metrics.LastAnnouncedVersion = p.lastSuccessful
		}
		var total int64
		if p.current != nil {
			for _, t := range p.current.Engine.Types {
				total += int64(t.PopulatedOrdinals().Len())
			}
		}
		p.metrics.TotalPopulatedOrdinals = total
	}
	if p.collector != nil {
		p.collector.Collect(p.metrics)
	}
}

// cycle runs the stages of a cycle (AbstractHollowProducer.runCycle) and
// reports whether it published a new state.
func (p *Producer) cycle(ctx context.Context, ls listeners, version int64, populate populateFunc) (published bool, err error) {
	e := p.engine
	defer func() {
		if err != nil {
			e.ResetToLastPrepareForNextCycle()
		}
	}()
	e.PrepareForNextCycle()
	e.SetHeaderTag(HeaderTagCycleStart, strconv.FormatInt(time.Now().UnixMilli(), 10))
	if err := p.populate(ls, version, populate); err != nil {
		return false, err
	}
	if !e.HasChangedSinceLastCycle() {
		e.ResetToLastPrepareForNextCycle()
		ls.fire(func(l any) {
			if pl, ok := l.(PublishListener); ok {
				pl.OnNoDeltaAvailable(version)
			}
		})
		return false, nil
	}
	if err := ctx.Err(); err != nil {
		return false, err
	}
	schemaChanged := p.current != nil && !sameSchemas(e.Schemas(), p.current.Engine)
	p.updateHeaderTags(version, schemaChanged)

	art := &artifacts{}
	defer art.cleanup()
	if err := p.publish(ctx, ls, version, art); err != nil {
		return false, p.withdraw(ctx, art, err)
	}
	// The state the delta is applied to, as it is before: type states are
	// immutable, so a copy of the engine keeps observing it.
	var previous *read.Engine
	if p.current != nil {
		e := *p.current.Engine
		previous = &e
	}
	var pending *read.Engine
	if p.integrityCheck {
		pending, err = p.checkIntegrity(ls, version, art, schemaChanged)
	} else {
		pending, err = p.noIntegrityCheck(art, schemaChanged)
		if schemaChanged && art.snapshot != nil {
			previous = nil // read from the snapshot alone
		}
	}
	if err != nil {
		return false, p.withdraw(ctx, art, err)
	}
	candidate := &ReadState{Version: version, Engine: pending, previous: previous}
	if err := p.validate(ctx, ls, candidate); err != nil {
		p.rollBack(pending, art)
		return false, p.withdraw(ctx, art, err)
	}
	if err := p.announce(ctx, ls, candidate); err != nil {
		p.rollBack(pending, art)
		return false, err
	}
	p.current = candidate
	p.lastSuccessful = version
	return true, nil
}

func (p *Producer) populate(ls listeners, version int64, populate populateFunc) (err error) {
	ls.fire(func(l any) {
		if pl, ok := l.(PopulateListener); ok {
			pl.OnPopulateStart(version)
		}
	})
	start := time.Now()
	defer func() {
		status := Status{Version: version, Err: err, Elapsed: time.Since(start)}
		ls.fire(func(l any) {
			if pl, ok := l.(PopulateListener); ok {
				pl.OnPopulateComplete(status)
			}
		})
	}()
	if err := populate(ls, &WriteState{engine: p.engine, version: version, prior: p.current}); err != nil {
		return fmt.Errorf("populate version %d: %w", version, err)
	}
	return nil
}

// updateHeaderTags sets the tags Java's producer writes for a cycle that
// publishes (AbstractHollowProducer.updateHeaderTags).
func (p *Producer) updateHeaderTags(version int64, schemaChanged bool) {
	e := p.engine
	e.SetHeaderTag(HeaderTagSchemaHash, schemaHash(e.Schemas()))
	if schemaChanged {
		e.SetHeaderTag(HeaderTagSchemaChange, "true")
	} else {
		e.DeleteHeaderTag(HeaderTagSchemaChange)
	}
	e.SetHeaderTag(HeaderTagToVersion, strconv.FormatInt(version, 10))
	e.DeleteHeaderTag(HeaderTagTypeReshardingInvoked)
	counter := int64(0)
	if p.current != nil {
		if v, err := strconv.ParseInt(p.current.Engine.Header.HeaderTags[HeaderTagDeltaChainCounter], 10, 64); err == nil {
			counter = v
		}
	}
	e.SetHeaderTag(HeaderTagDeltaChainCounter, strconv.FormatInt(counter+1, 10))
	e.SetHeaderTag(HeaderTagPartitionedOrdinalMap, "false")
}

// artifacts are the staged blobs of a cycle.
type artifacts struct {
	snapshot, delta, reverseDelta, header StagedBlob
	// published are the blobs handed to the publisher, in order.
	published []StagedBlob
}

// withdraw removes the blobs a failed cycle published, when the publisher
// is a Withdrawer, and returns the cycle's error cause joined with any
// withdrawal errors.
func (p *Producer) withdraw(ctx context.Context, art *artifacts, cause error) error {
	w, ok := p.publisher.(Withdrawer)
	if !ok || len(art.published) == 0 {
		return cause
	}
	// The cycle may have failed because ctx is done; withdrawing must still
	// happen.
	ctx = context.WithoutCancel(ctx)
	errs := []error{cause}
	for i := len(art.published) - 1; i >= 0; i-- {
		b := art.published[i]
		if err := w.Withdraw(ctx, b); err != nil {
			errs = append(errs, fmt.Errorf("withdraw %s of the failed cycle: %w", BlobName(b), err))
		}
	}
	return errors.Join(errs...)
}

func (a *artifacts) cleanup() {
	for _, b := range []StagedBlob{a.snapshot, a.delta, a.reverseDelta, a.header} {
		if b != nil {
			_ = b.Cleanup()
		}
	}
}

// publish stages and publishes the cycle's blobs
// (AbstractHollowProducer.publish): the header blob, then, continuing a
// delta chain, the delta and reverse delta, then the snapshot when one is
// due.
func (p *Producer) publish(ctx context.Context, ls listeners, version int64, art *artifacts) (err error) {
	ls.fire(func(l any) {
		if pl, ok := l.(PublishListener); ok {
			pl.OnPublishStart(version)
		}
	})
	start := time.Now()
	defer func() {
		status := Status{Version: version, Err: err, Elapsed: time.Since(start)}
		ls.fire(func(l any) {
			if pl, ok := l.(PublishListener); ok {
				pl.OnPublishComplete(status)
			}
		})
	}()
	e := p.engine
	if p.current == nil || p.integrityCheck || p.numStatesUntilNextSnapshot <= 0 {
		if art.snapshot, err = p.stage(ls, SnapshotBlob, VersionNone, version, e.WriteSnapshot); err != nil {
			return err
		}
	}
	if art.header, err = p.stageBlob(HeaderBlob, VersionNone, version, e.WriteHeader); err != nil {
		return fmt.Errorf("stage header blob: %w", err)
	}
	if err := p.publisher.Publish(ctx, art.header); err != nil {
		art.published = append(art.published, art.header) // it may be partly there
		return fmt.Errorf("publish header blob %d: %w", version, err)
	}
	art.published = append(art.published, art.header)
	if p.current == nil {
		p.numStatesUntilNextSnapshot = p.numStatesBetweenSnapshots
		return p.publishBlob(ctx, ls, art, art.snapshot)
	}
	from := p.current.Version
	if art.delta, err = p.stage(ls, DeltaBlob, from, version, e.WriteDelta); err != nil {
		return err
	}
	if art.reverseDelta, err = p.stage(ls, ReverseDeltaBlob, version, from, e.WriteReverseDelta); err != nil {
		return err
	}
	if err := p.publishBlob(ctx, ls, art, art.delta); err != nil {
		return err
	}
	if err := p.publishBlob(ctx, ls, art, art.reverseDelta); err != nil {
		return err
	}
	p.numStatesUntilNextSnapshot--
	if p.numStatesUntilNextSnapshot < 0 {
		p.numStatesUntilNextSnapshot = p.numStatesBetweenSnapshots
		return p.publishBlob(ctx, ls, art, art.snapshot)
	}
	return nil
}

func (p *Producer) stage(ls listeners, t BlobType, from, to int64, write func(io.Writer) error) (StagedBlob, error) {
	start := time.Now()
	b, err := p.stageBlob(t, from, to, write)
	if err != nil {
		err = fmt.Errorf("stage %s %d: %w", t, to, err)
	}
	status := BlobStatus{Type: t, FromVersion: from, ToVersion: to, Err: err, Elapsed: time.Since(start)}
	if b != nil {
		status.Blob = b
	}
	ls.fire(func(l any) {
		if pl, ok := l.(PublishListener); ok {
			pl.OnBlobStage(status)
		}
	})
	return b, err
}

func (p *Producer) publishBlob(ctx context.Context, ls listeners, art *artifacts, b StagedBlob) error {
	start := time.Now()
	art.published = append(art.published, b) // even on error: it may be partly there
	err := p.publisher.Publish(ctx, b)
	if err != nil {
		err = fmt.Errorf("publish %s: %w", BlobName(b), err)
	}
	status := BlobStatus{Blob: b, Type: b.Type(), FromVersion: b.FromVersion(), ToVersion: b.ToVersion(), Err: err, Elapsed: time.Since(start)}
	ls.fire(func(l any) {
		if pl, ok := l.(PublishListener); ok {
			pl.OnBlobPublish(status)
		}
	})
	return err
}

func (p *Producer) validate(ctx context.Context, ls listeners, state *ReadState) error {
	if p.skipValidation != nil && p.skipValidation() {
		return nil
	}
	ls.fire(func(l any) {
		if vl, ok := l.(ValidationStatusListener); ok {
			vl.OnValidationStatusStart(state.Version)
		}
	})
	start := time.Now()
	status := ValidationStatus{Version: state.Version}
	for _, l := range ls {
		if v, ok := l.(Validator); ok {
			status.Results = append(status.Results, runValidator(ctx, v, state))
		}
	}
	status.Elapsed = time.Since(start)
	ls.fire(func(l any) {
		if vl, ok := l.(ValidationStatusListener); ok {
			vl.OnValidationStatusComplete(status)
		}
	})
	if !status.Passed() {
		return &ValidationStatusError{Status: status}
	}
	return nil
}

func (p *Producer) announce(ctx context.Context, ls listeners, state *ReadState) (err error) {
	if p.announcer == nil {
		return nil
	}
	ls.fire(func(l any) {
		if al, ok := l.(AnnouncementListener); ok {
			al.OnAnnouncementStart(state.Version)
		}
	})
	start := time.Now()
	defer func() {
		status := Status{Version: state.Version, Err: err, Elapsed: time.Since(start), ReadState: state}
		ls.fire(func(l any) {
			if al, ok := l.(AnnouncementListener); ok {
				al.OnAnnouncementComplete(status)
			}
		})
	}()
	if err := p.announcer.Announce(ctx, state.Version); err != nil {
		return fmt.Errorf("announce version %d: %w", state.Version, err)
	}
	return nil
}

// schemaHash is HollowSchemaHash: the hash of the schemas' DSL, by name.
func schemaHash(schemas []schema.Schema) string {
	sorted := slices.Clone(schemas)
	slices.SortFunc(sorted, func(a, b schema.Schema) int { return strings.Compare(a.Name, b.Name) })
	var sb strings.Builder
	for _, s := range sorted {
		sb.WriteString(s.String())
	}
	return strconv.Itoa(int(hollowenc.HashString(sb.String())))
}

// sameSchemas reports whether a read state has exactly the given schemas
// (HollowStateEngine.hasIdenticalSchemas).
func sameSchemas(schemas []schema.Schema, state *read.Engine) bool {
	if len(schemas) != len(state.Types) {
		return false
	}
	byName := make(map[string]string, len(schemas))
	for _, s := range schemas {
		byName[s.Name] = s.String()
	}
	for _, t := range state.Types {
		if byName[t.Schema.Name] != t.Schema.String() {
			return false
		}
	}
	return true
}
