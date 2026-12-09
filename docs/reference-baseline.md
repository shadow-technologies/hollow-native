# Hollow Java Reference Baseline

This repository uses the Netflix Hollow Java implementation as the behavioral
reference for the Go implementation.

## Submodule

- Path: `third_party/hollow-java`
- Remote: `https://github.com/Netflix/hollow.git`
- Baseline commit: `d2bc9893cb59672969ea5e5007e4e01d54b015fc`

All compatibility fixtures and parity tests should record the Java reference
commit that generated them. When the submodule is upgraded, regenerate affected
fixtures and update the compatibility matrix in the same change.

## Scope

The first Go-native compatibility target is the core Hollow data format and SDK:

1. schemas and binary schema encoding
2. blob headers, snapshots, deltas, and reverse deltas
3. read state engine behavior
4. write state engine behavior
5. producer and consumer orchestration
6. indexing, filtering, checksums, and operational tooling

Java UI servers and Java-specific adapters are reference material, not initial
Go API commitments.
