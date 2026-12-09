package index

import "github.com/shadow-technologies/hollow-native/go/read"

type refreshTransitionListener = interface {
	BlobLoaded(kind string, fromVersion, toVersion int64)
	SnapshotApplied(version int64, engine read.Engine)
	DeltaApplied(fromVersion, toVersion int64, engine read.Engine)
}

type refreshTransitionRegistrar interface {
	AddRefreshTransitionListener(listener refreshTransitionListener)
	RemoveRefreshTransitionListener(listener refreshTransitionListener)
}

func sameRegistrar(a, b refreshTransitionRegistrar) (equal bool) {
	defer func() {
		if recover() != nil {
			equal = false
		}
	}()
	return a == b
}
