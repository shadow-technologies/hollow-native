// SPDX-License-Identifier: Apache-2.0

package docsite

// Movie is a record of the data model the documentation uses throughout.
type Movie struct {
	ID          int64   `hollow:"id,key"`
	Title       string  `hollow:"title,inline"`
	ReleaseYear int32   `hollow:"releaseYear"`
	Actors      []Actor `hollow:"actors,set"`
}

// Actor is referenced by Movie.
type Actor struct {
	ActorID   int64  `hollow:"actorId,key"`
	ActorName string `hollow:"actorName,inline"`
}
