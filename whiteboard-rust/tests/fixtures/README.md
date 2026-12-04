# Interoperability fixture provenance

Generated 2026-11-17 by `scripts/export-fixtures.py`, which compiles unchanged
Apple WhiteboardCore sources alongside `scripts/export-fixtures.swift` in a
temporary module. SwiftProtobuf is pinned to 1.38.1, matching the Apple lockfile.
`verify-kotlin-fixtures.py` then compiled unchanged Kotlin domain/protocol sources
with Kotlin 2.3.21, serialization 1.11.0, immutable collections 0.4.0 and protobuf
4.35.1. It independently confirmed the canonical operation JSON, Hello/profile,
protobuf controls/live semantics, snapshots and state digests, and emitted the
`kotlin-*` artifacts. Both producers ran successfully; these are not Rust
round-trip fixtures.

- `object-*.json`, `commit-*.json`, `erase.json`, `clear.json`, `profile.json`:
  every object and operation variant, including default fields, signed ARGB,
  Unicode and escaping. `user-profile.json` is the standalone profile.
- `operation-*.pb`, `hello.pb`, `live.pb`, `snapshot-*.pb`, `reliable-chunk.pb`:
  protocol-5 envelopes. Protobuf field order is not canonical: tests compare
  decoded message values, while JSON payload bytes must match exactly.
- `snapshot.bin`, `digest.bin`, `kotlin-snapshot.bin`, `kotlin-digest.bin`:
  canonical WBS4 snapshot and WBD4 set digest from both platform implementations.
- `conflict-*.json`: equal identities with text values U+E000/U+10000, exposing
  UTF-16 vs UTF-8 lexical ordering differences.
- `fragment-id.txt`: actual Swift eraser lineage hash.
- `escaped-string.json`: Kotlin-compatible control/quote/slash escaping.

The Rust tests also shuffle input key order, remove default fields, inject
malformed messages, and test invalid bounds without treating invalid operations
as interop fixtures. Regenerate both producers and review changes whenever
platform wire behavior changes.
