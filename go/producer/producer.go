package producer

import (
	"bytes"
	"context"
	"fmt"
	"sync"
	"time"

	"github.com/shadow-technologies/hollow-native/go/read"
	"github.com/shadow-technologies/hollow-native/go/write"
)

type Publisher interface {
	PublishSnapshot(ctx context.Context, version int64, data []byte) error
}

type DeltaPublisher interface {
	PublishDelta(ctx context.Context, fromVersion, toVersion int64, data []byte) error
	PublishReverseDelta(ctx context.Context, fromVersion, toVersion int64, data []byte) error
}

type Announcer interface {
	Announce(ctx context.Context, version int64) error
}

type Validator interface {
	Validate(ctx context.Context, version int64, engine read.Engine) error
}

type ValidatorFunc func(context.Context, int64, read.Engine) error

func (f ValidatorFunc) Validate(ctx context.Context, version int64, engine read.Engine) error {
	return f(ctx, version, engine)
}

type Producer struct {
	publisher                 Publisher
	announcer                 Announcer
	validators                []Validator
	listeners                 []CycleListener
	metrics                   CycleMetricsCollector
	numStatesBetweenSnapshots int
	statesUntilNextSnapshot   int
	lastWriteState            *write.Engine
	lastVersion               int64
}

// CycleState exposes ergonomic write helpers for producer cycle callbacks.
type CycleState struct {
	engine *write.Engine
}

// AddStruct appends one struct record using `hollow` tags for schema mapping.
func (s *CycleState) AddStruct(value any) (int32, error) {
	return write.AddStruct(s.engine, value)
}

// Engine returns the underlying write engine for advanced use cases.
func (s *CycleState) Engine() *write.Engine {
	return s.engine
}

type Option func(*Producer)

type CycleListener interface {
	BeginCycle(version int64)
	CycleSucceeded(version int64)
	CycleFailed(version int64, err error)
}

type CycleMetricsCollector interface {
	CycleStarted(version int64)
	CycleSucceeded(version int64)
	CycleFailed(version int64)
}

func New(publisher Publisher, opts ...Option) (*Producer, error) {
	if publisher == nil {
		return nil, fmt.Errorf("publisher is required")
	}
	p := &Producer{publisher: publisher}
	for _, opt := range opts {
		opt(p)
	}
	return p, nil
}

func WithAnnouncer(announcer Announcer) Option {
	return func(p *Producer) {
		p.announcer = announcer
	}
}

func WithValidator(validator Validator) Option {
	return func(p *Producer) {
		p.validators = append(p.validators, validator)
	}
}

func WithCycleListener(listener CycleListener) Option {
	return func(p *Producer) {
		p.listeners = append(p.listeners, listener)
	}
}

func WithMetricsCollector(metrics CycleMetricsCollector) Option {
	return func(p *Producer) {
		p.metrics = metrics
	}
}

func WithNumStatesBetweenSnapshots(states int) Option {
	return func(p *Producer) {
		if states < 0 {
			states = 0
		}
		p.numStatesBetweenSnapshots = states
	}
}

func (p *Producer) RunSnapshotCycle(ctx context.Context, version int64, populate func(*write.Engine) error) error {
	p.notifyBegin(version)
	engine := write.New()
	if err := populate(engine); err != nil {
		p.notifyFailed(version, err)
		return err
	}
	if err := p.publishCandidate(ctx, version, engine, p.lastWriteState, p.lastVersion); err != nil {
		p.notifyFailed(version, err)
		return err
	}
	p.lastWriteState = engine.Clone()
	p.lastVersion = version
	p.notifySuccess(version)
	return nil
}

// RunCycle runs one producer cycle using an auto-generated monotonic version.
//
// The returned version is the version that was published/announced.
func (p *Producer) RunCycle(ctx context.Context, populate func(*CycleState) error) (int64, error) {
	version := time.Now().UnixMilli()
	if version <= p.lastVersion {
		version = p.lastVersion + 1
	}
	if err := p.RunCycleVersion(ctx, version, populate); err != nil {
		return 0, err
	}
	return version, nil
}

// RunCycleVersion runs one producer cycle with an explicit version and an
// ergonomic cycle-state callback.
func (p *Producer) RunCycleVersion(ctx context.Context, version int64, populate func(*CycleState) error) error {
	if populate == nil {
		return fmt.Errorf("populate callback is required")
	}
	return p.RunSnapshotCycle(ctx, version, func(engine *write.Engine) error {
		return populate(&CycleState{engine: engine})
	})
}

func (p *Producer) RunCompactionCycle(ctx context.Context, version int64, config write.CompactionConfig) (int64, error) {
	if p.lastWriteState == nil {
		return 0, nil
	}
	if !p.lastWriteState.NeedsCompaction(config) {
		return 0, nil
	}
	candidate := p.lastWriteState.Clone()
	remap := candidate.CompactWithConfig(config)
	if len(remap) == 0 {
		return 0, nil
	}
	p.notifyBegin(version)
	if err := p.publishCandidate(ctx, version, candidate, nil, 0); err != nil {
		p.notifyFailed(version, err)
		return 0, err
	}
	p.lastWriteState = candidate
	p.lastVersion = version
	p.notifySuccess(version)
	return version, nil
}

func (p *Producer) LastVersion() int64 {
	return p.lastVersion
}

func (p *Producer) RestoreFromReadState(version int64, engine read.Engine) error {
	restored, err := write.RestoreFromRead(engine)
	if err != nil {
		return err
	}
	p.lastWriteState = restored
	p.lastVersion = version
	p.statesUntilNextSnapshot = p.numStatesBetweenSnapshots
	return nil
}

func (p *Producer) publishCandidate(ctx context.Context, version int64, engine *write.Engine, previous *write.Engine, previousVersion int64) error {
	var buf bytes.Buffer
	if err := engine.WriteSnapshot(&buf); err != nil {
		return err
	}
	readEngine, err := read.ReadSnapshot(bytes.NewReader(buf.Bytes()))
	if err != nil {
		return err
	}
	for _, validator := range p.validators {
		if err := validator.Validate(ctx, version, readEngine); err != nil {
			return err
		}
	}
	deltaPublisher, hasDeltaPublisher := p.publisher.(DeltaPublisher)
	publishSnapshot, nextSnapshotCounter := p.snapshotPublicationDecision(previous != nil, hasDeltaPublisher)
	if publishSnapshot {
		if err := p.publisher.PublishSnapshot(ctx, version, buf.Bytes()); err != nil {
			return err
		}
	}
	if previous != nil {
		if hasDeltaPublisher {
			var delta bytes.Buffer
			if err := engine.WriteDeltaFrom(previous, &delta); err != nil {
				return err
			}
			if err := deltaPublisher.PublishDelta(ctx, previousVersion, version, delta.Bytes()); err != nil {
				return err
			}
			var reverseDelta bytes.Buffer
			if err := engine.WriteReverseDeltaTo(previous, &reverseDelta); err != nil {
				return err
			}
			if err := deltaPublisher.PublishReverseDelta(ctx, version, previousVersion, reverseDelta.Bytes()); err != nil {
				return err
			}
		}
	}
	if p.announcer != nil {
		if err := p.announcer.Announce(ctx, version); err != nil {
			return err
		}
	}
	p.statesUntilNextSnapshot = nextSnapshotCounter
	return nil
}

func (p *Producer) snapshotPublicationDecision(hasPrevious bool, hasDeltaPublisher bool) (bool, int) {
	if !hasPrevious {
		return true, p.numStatesBetweenSnapshots
	}
	if !hasDeltaPublisher || p.numStatesBetweenSnapshots <= 0 {
		return true, p.statesUntilNextSnapshot
	}
	if p.statesUntilNextSnapshot > 0 {
		return false, p.statesUntilNextSnapshot - 1
	}
	return true, p.numStatesBetweenSnapshots
}

func (p *Producer) notifyBegin(version int64) {
	if p.metrics != nil {
		p.metrics.CycleStarted(version)
	}
	for _, listener := range p.listeners {
		listener.BeginCycle(version)
	}
}

func (p *Producer) notifySuccess(version int64) {
	if p.metrics != nil {
		p.metrics.CycleSucceeded(version)
	}
	for _, listener := range p.listeners {
		listener.CycleSucceeded(version)
	}
}

func (p *Producer) notifyFailed(version int64, err error) {
	if p.metrics != nil {
		p.metrics.CycleFailed(version)
	}
	for _, listener := range p.listeners {
		listener.CycleFailed(version, err)
	}
}

type InMemoryPublisher struct {
	mu            sync.RWMutex
	snapshots     map[int64][]byte
	deltas        map[[2]int64][]byte
	reverseDeltas map[[2]int64][]byte
}

func NewInMemoryPublisher() *InMemoryPublisher {
	return &InMemoryPublisher{
		snapshots:     map[int64][]byte{},
		deltas:        map[[2]int64][]byte{},
		reverseDeltas: map[[2]int64][]byte{},
	}
}

func (p *InMemoryPublisher) PublishSnapshot(_ context.Context, version int64, data []byte) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.snapshots[version] = append([]byte(nil), data...)
	return nil
}

func (p *InMemoryPublisher) Snapshot(version int64) ([]byte, bool) {
	p.mu.RLock()
	defer p.mu.RUnlock()
	data, ok := p.snapshots[version]
	return append([]byte(nil), data...), ok
}

func (p *InMemoryPublisher) PublishDelta(_ context.Context, fromVersion, toVersion int64, data []byte) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.deltas[[2]int64{fromVersion, toVersion}] = append([]byte(nil), data...)
	return nil
}

func (p *InMemoryPublisher) PublishReverseDelta(_ context.Context, fromVersion, toVersion int64, data []byte) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.reverseDeltas[[2]int64{fromVersion, toVersion}] = append([]byte(nil), data...)
	return nil
}

func (p *InMemoryPublisher) Delta(fromVersion, toVersion int64) ([]byte, bool) {
	p.mu.RLock()
	defer p.mu.RUnlock()
	data, ok := p.deltas[[2]int64{fromVersion, toVersion}]
	return append([]byte(nil), data...), ok
}

func (p *InMemoryPublisher) ReverseDelta(fromVersion, toVersion int64) ([]byte, bool) {
	p.mu.RLock()
	defer p.mu.RUnlock()
	data, ok := p.reverseDeltas[[2]int64{fromVersion, toVersion}]
	return append([]byte(nil), data...), ok
}

func (p *InMemoryPublisher) SnapshotVersions() []int64 {
	p.mu.RLock()
	defer p.mu.RUnlock()
	versions := make([]int64, 0, len(p.snapshots))
	for version := range p.snapshots {
		versions = append(versions, version)
	}
	return versions
}

type InMemoryAnnouncer struct {
	mu      sync.RWMutex
	version int64
}

func (a *InMemoryAnnouncer) Announce(_ context.Context, version int64) error {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.version = version
	return nil
}

func (a *InMemoryAnnouncer) Latest(context.Context) (int64, error) {
	a.mu.RLock()
	defer a.mu.RUnlock()
	return a.version, nil
}
