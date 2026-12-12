# Validation

A producer can check each new state before consumers see it, and refuse to
announce a state that fails. This page explains when validation runs, what a
validator sees and reports, the validators that ship with Hollow, and the
integrity check that runs before them. After it you can decide which checks
stand between your source of truth and your consumers.
{ .hn-lead }

## When validation runs

In each [cycle](producers-and-consumers.md#the-producer-cycle) the producer
publishes the new state's blobs, reads the state back and checks its
integrity, runs the validators, and announces the version only if all of
them pass. Validation therefore sees the state exactly as consumers would
load it. When it fails, the producer returns to the last announced state, and
its next cycle publishes a delta from there. A failed state's blobs can be
loaded to inspect what went wrong, unless the producer removed them (the Go and
Rust producers do when the blob store allows it).

## Validators

A *validator* has a name and a check. The check receives the new state, and
can also read the previous one, and returns a result:

* **passed**;
* **failed**, with a message;
* **error**, for a validator that could not perform its check (a validator
  that crashes is reported as an error).

A result can carry named details that help whoever investigates a failure.
Validators run in the order they were registered, and every one runs even
after one has failed, so that a cycle reports all its problems at once. A
producer can also be told to skip validation for a cycle, for example to
publish an intended large change that a record count validator would reject.

The name should identify the validator and what it checks, so that two
instances of one validator for different types report different names.

## The validators

Java's producer ships six validators, and the Go and Rust implementations
have the same six. They pass and fail where Java's do and report the same names, messages
and details, so alerts keyed on them work for either implementation.

| Validator | Fails a cycle when |
| --- | --- |
| Duplicate data detection | Two or more records of a type have the same primary key (or the same values of given field paths). |
| Record count variance | A type's record count changes from the previous cycle by more than a percentage, either way. |
| Record count percent change | The records a cycle adds, removes or updates exceed a fraction of the previous count. |
| Minimum record count | A type has fewer records than a threshold. |
| Null primary key field | A record has a null primary key field, or a null reference on the way to one. |
| Object modification | A function you give rejects a record's previous and new version (records matched by primary key). |

The record count validators pass on the first cycle of a delta chain, which
has no previous count to compare with.

## The integrity check

Before the validators run, the producer checks the integrity of what it
published: it reads the new snapshot, applies the delta to the previous state
and the reverse delta to the new one, and compares their
[checksums](../reference/blob-format.md#checksums). A mismatch would mean a
bug in the producer, and fails the cycle. The check is on by default, and
type resharding requires it.

!!! go "In Go"
    [Validate](../go/validate.md) writes a validator, registers the shipped
    ones, and reads the results of a failed cycle.

!!! rust "In Rust"
    [Validate](../rust/validate.md) writes a validator, registers the
    shipped ones, and reads the results of a failed cycle.
