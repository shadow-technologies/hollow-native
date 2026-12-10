# Add records

This page covers the ways records get into a Hollow state: Go structs through
the struct mapping (the usual way), several goroutines adding at once, data
arriving as JSON, *flat records* for the incremental producer, and the
low-level write API, which builds records field by field for any data model,
including ones that are only known at run time. After it you can feed a
producer from whatever form your source of truth delivers.
{ .hn-lead }

Every record added becomes a record of the state, and identical records are
stored once ([Records, ordinals and deduplication](../concepts/records-and-ordinals.md#deduplication)).

## Adding structs

`state.Add(value)` in a producer cycle, and [`write.AddStruct`][write.AddStruct]
on a write engine, add a struct and every record it references. They are the
Go counterpart of Java's `HollowObjectMapper.add`. The type of each struct is
registered the first time a value of it is added; to register the data model
before any record is added, which a [restore](produce.md#restoring-at-startup)
needs, call `InitializeDataModelFromStructs` with one value of each top-level
struct (Java's `initializeTypeState` / `initializeDataModel`). Types the
structs reference are registered with them.

[Model your data](model-data.md) describes the mapping from Go types to
Hollow schemas: field types, primary keys, type names, inlined and referenced
fields, collections ([Data model and schemas](../concepts/data-model.md)
explains the terms).

Identical records are stored once, whether they come from one value or from
many: adding the same actor from two movies stores one `Actor` record.

## Adding from several goroutines

Adding records is safe for concurrent use: a cycle's callback can fan the
work out to as many goroutines as it likes, as long as all of them have
finished when it returns. Goroutines adding to the same type mostly proceed
in parallel.

```go
func publishConcurrently(ctx context.Context, p *producer.Producer, movies []Movie, workers int) (int64, error) {
	return p.RunCycle(ctx, func(state *producer.WriteState) error {
		var (
			wg       sync.WaitGroup
			mu       sync.Mutex
			firstErr error
		)
		for w := range workers {
			wg.Add(1)
			go func() {
				defer wg.Done()
				for i := w; i < len(movies); i += workers {
					if _, err := state.Add(movies[i]); err != nil {
						mu.Lock()
						if firstErr == nil {
							firstErr = err
						}
						mu.Unlock()
						return
					}
				}
			}()
		}
		wg.Wait() // every add must be done before the callback returns
		return firstErr
	})
}
```

If an add is still running when the cycle starts writing its blobs (the
callback returned too early), the add fails with
[`write.ErrNotAcceptingRecords`][write.ErrNotAcceptingRecords] and changes
nothing, and the cycle fails with
[`write.ErrAddDuringWrite`][write.ErrAddDuringWrite] instead of publishing a
state without that record (unless the add was refused only after the last
blob was written). This is a safety net that costs correct code nothing, not
a way to synchronize: wait for the goroutines, as above.

The order in which records are added changes the ordinals they get, but
never the data a state holds. From one goroutine, ordinals are assigned
exactly as they would be without concurrency. [Measured performance](../compatibility/performance.md)
compares single and concurrent population with Java's.

## JSON and other formats

Java's `hollow-jsonadapter`, which parses JSON straight into a write state
according to its schemas, is not ported, nor is the Zeno adapter. In Go,
decode the input into the structs of the data model with the decoder of its
format, and add them:

```go
func publishJSON(ctx context.Context, p *producer.Producer, r io.Reader) (int64, error) {
	var movies []Movie
	if err := json.NewDecoder(r).Decode(&movies); err != nil {
		return 0, err
	}
	return publishMovies(ctx, p, movies)
}
```

This decodes a JSON array such as:

```go
const moviesJSON = `[
	{"id": 1, "title": "The Matrix", "releaseYear": 1999,
	 "actors": [{"actorId": 101, "actorName": "Keanu Reeves"}]},
	{"id": 2, "title": "Beasts of No Nation", "releaseYear": 2015}
]`
```

`encoding/json` matches the keys to the struct fields regardless of case;
add `json` tags where the names differ more. A field missing from the input
is left at its zero value, which is a null only for pointer, slice and map
fields. For data whose shape is only known at run time, build records with
the [low-level write API](#the-low-level-write-api) from a schema instead.

The opposite direction, a Hollow record as JSON, is
[`stringifier.ObjectJSON`][stringifier.ObjectJSON] (Java's
`HollowRecordJsonStringifier`).

## Memoizing records

Java's object mapper recognises a field `__assigned_ordinal` and uses it to
skip adding a POJO it has seen before. The Go mapping has no counterpart.
Adding the same value twice is correct, since identical records are stored
once, but it costs the work of encoding it again. If many records reference
one large, shared value, add it once and keep its ordinal with the
[low-level write API](#the-low-level-write-api).

## Flat records

An incremental producer carries each added or modified record as a
[`write.FlatRecord`][write.FlatRecord]: the record together with every record
it references, encoded independently of any write engine (Java's
`FlatRecord`). `AddOrModify(movie)` builds one from a struct for you; with a
[`write.FlatRecordWriter`][write.FlatRecordWriter] you can build one field by
field, adding referenced records first and the top-level record last:

```go
func addMovieAsFlatRecord(state *producer.IncrementalWriteState, id int64, title string, year int32) error {
	w := write.NewFlatRecordWriter(state.Engine())
	movie, err := w.NewObjectRecord("Movie")
	if err != nil {
		return err
	}
	movie.SetLong("id", id)
	movie.SetString("title", title)
	movie.SetInt("releaseYear", year)
	if _, err := w.AddObject(movie); err != nil {
		return err
	}
	flat, err := w.Generate()
	if err != nil {
		return err
	}
	return state.AddOrModify(flat)
}
```

Fields left unset are null: this movie's `actors` reference is null. A flat
record is immutable and safe to share between goroutines;
`write.FlatRecordFromStruct` builds one from a struct.

## The low-level write API

Records can be added without structs, field by field, to any registered type.
This is how to populate a data model that is only known at run time, or one
that structs cannot express, declared in [schema text](model-data.md#schema-text),
such as a set hashed by a field that is not its elements' primary key. Here
the set type `CastByName` is hashed by the actor's name:

```go
const castSchemaText = `
Actor @PrimaryKey(actorId) {
	long actorId;
	string actorName;
}

CastByName Set<Actor> @HashKey(actorName);
`

func newCastEngine() (*write.Engine, error) {
	schemas, err := schema.ParseAll(castSchemaText)
	if err != nil {
		return nil, err
	}
	engine := write.New()
	for _, s := range schemas {
		if err := engine.AddType(s); err != nil {
			return nil, err
		}
	}
	return engine, nil
}
```

An [`write.ObjectRecord`][write.ObjectRecord] (Java's
`HollowObjectWriteRecord`) collects one record's fields; `AddObject` adds it
and returns its ordinal, by which other records refer to it. Referenced
records are therefore added first. `AddList`, `AddSet` and `AddMap` add
collection records from the ordinals of their elements:

```go
func addCast(engine *write.Engine, actors []Actor) (int32, error) {
	record, err := engine.NewObjectRecord("Actor")
	if err != nil {
		return -1, err
	}
	var elements []write.Ref
	for _, a := range actors {
		record.Reset()
		record.SetLong("actorId", a.ActorID)
		record.SetString("actorName", a.ActorName)
		ordinal, err := engine.AddObject(record)
		if err != nil {
			return -1, err
		}
		elements = append(elements, write.Ref(ordinal))
	}
	return engine.AddSet("CastByName", elements)
}
```

A record is reused after `Reset`, which clears every field to null; once its
buffers have grown it allocates nothing. Setting an unknown field, or a value
of the wrong type, records an error that `AddObject` returns. In a producer
cycle, the same calls work on `state.Engine()`.

Read back, the set is looked up by name:

```go
func findActorID(engine read.Engine, cast int32, name string) (int64, bool) {
	sets, ok1 := engine.Type("CastByName")
	actors, ok2 := engine.Type("Actor")
	if !ok1 || !ok2 {
		return 0, false
	}
	actor, ok := sets.Set.FindElement(cast, name)
	if !ok {
		return 0, false
	}
	return actors.Object.ReadLong(actor, "actorId")
}
```

```text title="Output"
Hugo Weaving has id 104
```

`AddString` adds a record of the conventional type `String { string value; }`
in one call, and [`write.Record`][write.Record], a map from field name to
value, is a slower but shorter way to give a record's fields in tests and
tools.
