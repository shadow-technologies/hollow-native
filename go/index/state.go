// SPDX-License-Identifier: Apache-2.0

package index

import (
	"math"
	"strconv"

	"github.com/shadow-technologies/hollow-native/go/read"
)

// State is the consumer state an index answered a lookup from: the
// version and the engine holding the records whose ordinals the lookup
// returned. An index that follows a consumer (ListenForDeltaUpdates) moves
// from state to state; a lookup's result carries the state it was found
// in (HashMatches.State, UniqueKey.FindMatch), so that the records it names
// are read from that state and never from a newer one a refresh has
// reached meanwhile.
type State struct {
	// Version is the state's version, or math.MinInt64 (Hollow's
	// VERSION_NONE) when it is unknown: for an index built directly over an
	// engine whose header does not record its version.
	Version int64
	// Engine is the state itself.
	Engine read.Engine
}

// headerTagToVersion is the header tag in which producers record the
// version of a state (producer.HeaderTagToVersion).
const headerTagToVersion = "hollow.blob.to.version"

// stateOf is the State of an engine an index is built over directly: its
// version is read from the blob header.
func stateOf(engine read.Engine) State {
	v, err := strconv.ParseInt(engine.Header.HeaderTags[headerTagToVersion], 10, 64)
	if err != nil {
		v = math.MinInt64
	}
	return State{Version: v, Engine: engine}
}
