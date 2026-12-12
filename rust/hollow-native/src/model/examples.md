
# Examples

These run with the `derive` feature (`cargo test --features derive`), as
does every example of the repository that derives a model.

The movie model end to end: its schemas, the object mapper, a snapshot,
typed handles, a typed primary key index, and a value read back.

```
use std::collections::HashSet;

use hollow_native::Hollow;
use hollow_native::model::{Model, PrimaryKeyIndex};
use hollow_native::read::ReadState;
use hollow_native::write::WriteState;

#[derive(Hollow, Clone, Debug, PartialEq)]
struct Movie {
    #[hollow(key)]
    id: i64,
    #[hollow(inline)]
    title: String,
    release_year: i32,
    actors: HashSet<Actor>,
}

#[derive(Hollow, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Actor {
    #[hollow(key)]
    actor_id: i64,
    #[hollow(inline)]
    actor_name: String,
}

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let model = Model::<Movie>::new()?;
let schemas: Vec<String> = model.schemas().iter().map(|s| s.to_string().replace(['\n', '\t'], " ")).collect();
assert_eq!(schemas, [
    "Actor @PrimaryKey(actorId) {  long actorId;  string actorName; }",
    "SetOfActor Set<Actor> @HashKey(actorId);",
    "Movie @PrimaryKey(id) {  long id;  string title;  int releaseYear;  SetOfActor actors; }",
]);

// The object mapper: a movie and the records it references.
let matrix = Movie {
    id: 1,
    title: "The Matrix".to_owned(),
    release_year: 1999,
    actors: HashSet::from([Actor { actor_id: 101, actor_name: "Keanu Reeves".to_owned() }]),
};
let mut state = WriteState::new();
state.writer().add(&matrix)?;
let mut blob = Vec::new();
state.write_snapshot(&mut blob)?;
let read = ReadState::read_snapshot(&blob[..])?;

// Typed handles: each getter reads one field in place.
let view = model.bind(&read);
for movie in view.all() {
    assert_eq!(movie.title().map(|t| t.to_string()).as_deref(), Some("The Matrix"));
    assert_eq!(movie.release_year(), Some(1999));
    let actors = movie.actors().unwrap();
    assert_eq!(actors.iter().filter_map(|a| a.actor_id()).collect::<Vec<_>>(), [101]);
}

// A typed primary key, and the value read back.
let by_id = PrimaryKeyIndex::new(&model, &read)?;
let found = by_id.find(1).unwrap();
assert_eq!(found.read_owned()?, matrix);
# Ok(())
# }
```

A collection nested in a collection, with a name and a hash key of its
own, through the part options (what [`crate::codegen`] writes for a
schema the flat options cannot express):

```
use hollow_native::Hollow;
use hollow_native::model::{Model, SetOf};

#[derive(Hollow)]
struct Cell {
    x: i64,
    y: i64,
}

#[derive(Hollow)]
struct Sheet {
    #[hollow(type_name = "Matrix", element(type_name = "Row", hash_key = "x"))]
    rows: Vec<SetOf<Cell>>,
}

let model = Model::<Sheet>::new().unwrap();
let text: Vec<String> = model.schemas().iter().map(ToString::to_string).collect();
assert_eq!(text[1], "Row Set<Cell> @HashKey(x);");
assert_eq!(text[2], "Matrix List<Row>;");
```

What a user sees for the mistakes the trait system catches, each pinned
here with real derive input:

```compile_fail,E0277
use hollow_native::Hollow;

// error[E0277]: `Vec<i32>` cannot be a Hollow field in mode `Inline`
//   = note: `inline` applies to strings and `Option`s of scalars; ...
#[derive(Hollow)]
struct Scores {
    #[hollow(inline)]
    scores: Vec<i32>,
}
```

```compile_fail,E0277
use hollow_native::Hollow;

// error[E0277]: `Vec<String>` cannot be a `#[hollow(key)]` field
//   = note: a key through a reference is declared with
//     `#[hollow(primary_key = "field.path")]` on the struct
#[derive(Hollow)]
struct Tagged {
    #[hollow(key)]
    tags: Vec<String>,
}
```

```compile_fail,E0277
use hollow_native::Hollow;

// error[E0277]: `Option<i32>` does not map to a Hollow type
//   = note: ... elements of lists and sets, and keys and values of maps,
//     cannot be `Option`s or `u8`
#[derive(Hollow)]
struct Sparse {
    scores: Vec<Option<i32>>,
}
```

And two the derive itself refuses, with a message on the option:

```compile_fail
use hollow_native::Hollow;

// error: `shards = 3` is not a power of two; Hollow shards a type into 1, 2, 4, 8, ... shards
#[derive(Hollow)]
#[hollow(shards = 3)]
struct Big {
    id: i64,
}
```

```compile_fail
use hollow_native::Hollow;

// error: `Node` refers to itself: Hollow data models have no circular references ...
#[derive(Hollow)]
struct Node {
    next: Option<Box<Node>>,
}
```
