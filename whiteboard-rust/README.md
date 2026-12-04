# Rust Data Streams Whiteboard

A native egui desktop whiteboard with an SDK-independent protocol/session core and
an implemented Ditto Data Streams adapter targeting main nightly
**Rust SDK `=5.4.0-dev-nightly.20261204.3482`** from Ditto's CodeArtifact registry.

**Status:** local preview, protocol fixtures, recovery tests, and the desktop build
pass on Apple Silicon. The pinned nightly was published on December 4, 2026,
but the SDK build currently stops at CodeArtifact authentication on this host.
The adapter's API mappings are provisional; real networking and
Rust ↔ Apple/Android interoperability remain pending. See
[SDK contract and validation evidence](SDK_CONTRACT.md) and
[acceptance scenarios](ACCEPTANCE.md).

## Run local preview now

Install Rust through rustup and the macOS command-line developer tools. The
provisional toolchain is pinned to Rust 1.91.0; Cargo downloads the other tools,
including protoc. From the repository root:

```sh
cargo run --manifest-path whiteboard-rust/sdk-free/Cargo.toml --locked \
  -p whiteboard-app -- --data-dir /tmp/whiteboard-preview
```

Leave `DITTO_DATABASE_ID` and `DITTO_LICENSE` unset for preview. No `.env` is loaded
implicitly. Pen, line, rectangle, ellipse, text, eraser, clear, palette, profile,
people, transport diagnostics, hand/pan, and zoom are available. Text is placed
with a click; other drawing tools use a drag. Hand and zoom affect only your view.
Serif and rounded fonts use macOS system fonts when present, with a proportional
fallback. Losing keyboard focus does not pause networking. The Pause button and
window close control transport lifetime.

The SDK-free workspace compiles the **same source files**, excluding unpublished
SDK dependencies. Its `Cargo.lock` is checked in. Cargo still resolves optional
SDK dependencies in the main workspace even with `--no-default-features`, so use
the SDK-free manifest for builds without CodeArtifact access. Its manifests are generated mirrors:
run `python3 whiteboard-rust/scripts/check-harness.py --write` after changing
workspace dependencies. The harness deliberately exposes no `ditto` feature.

## Build with the main nightly SDK

The exact version above is the latest main nightly confirmed on December 4,
2026. Its [Rust publish job](https://github.com/getditto/ditto/actions/runs/47264293673/job/144816612253)
succeeded. Both SDK dependencies use the named `ditto-ca` registry configured in
the repository's `.cargo/config.toml`; credentials are supplied at runtime.

Authenticate with an AWS profile that can read Ditto's CodeArtifact domain, then
run from this repository (Cargo must discover its `.cargo/config.toml`):

```sh
aws sso login --profile CI-Engineer
export CARGO_REGISTRIES_DITTO_CA_TOKEN="$(aws codeartifact get-authorization-token \
  --profile CI-Engineer --domain ditto --domain-owner 273076074331 \
  --region us-east-1 --query authorizationToken --output text)"
cargo build --manifest-path whiteboard-rust/Cargo.toml -p whiteboard-app --features ditto
```

The profile must already be configured; substitute your own profile if needed.
An existing `CODEARTIFACT_AUTH_TOKEN` can instead be exported as
`CARGO_REGISTRIES_DITTO_CA_TOKEN`. Never save the token in the repository.
The first successful SDK build will generate the main workspace's `Cargo.lock`;
until then SDK compilation and the following collaboration checks remain pending.

## Collaboration

Use dedicated Whiteboard SmallPeersOnly credentials, matching the Apple/Android
apps. Supply both environment variables at runtime, or select a file explicitly:

```sh
cd whiteboard-rust
cargo build -p whiteboard-app --features ditto
cargo run --locked -p whiteboard-app --features ditto -- \
  --env ../.env --data-dir /tmp/whiteboard-rust-a
# In another terminal, using a distinct instance directory:
cargo run --locked -p whiteboard-app --features ditto -- \
  --env ../.env --data-dir /tmp/whiteboard-rust-b
```

Environment variables take precedence over the selected file. Partial or invalid
configuration reports an actionable error. Credentials are never compiled into
this app or included in its diagnostics. An initialization failure remains an
error; it does not silently substitute a fake network transport.

Each directory is exclusively locked while the app runs. It contains SDK
identity/configuration under `sdk/` plus atomic `metadata.json` profile and clock
reservations. The counters are keyed by SDK identity; sequence and Lamport blocks
are reserved independently and fsynced before publishing or acknowledging
operations. Keep a directory for a stable identity; use separate directories for
concurrent processes. Nothing persists the board log, objects, or previews.
When every participating process exits, the board disappears.

The initial networking configuration enables **LAN only**. macOS is the first
desktop target. Linux SDK/native-library/UI validation and Windows support are
pending; no nearby-radio support is claimed. The Rust 5.4 ↔ Kotlin/Swift 5.2
combination still needs the physical-device acceptance matrix.

## Code map

| Location | Responsibility |
|---|---|
| `crates/whiteboard-core` | Typed canonical JSON, generated protobuf, geometry, reducer, limits, operation log, clocks, previews, session admission |
| `crates/whiteboard-transport/src/recovery.rs` | Hello digests, four reliable assemblies per peer, one hydration slot, busy/retry, bounded buffering, off-thread finalization, application-before-Ack, reciprocal repair |
| `crates/whiteboard-transport/src/sdk.rs` | Provisional SDK construction, presence, retained acceptors, pair ownership, per-peer workers, bounded queues, owned ingress, max-send checks, lifecycle cancellation |
| `crates/whiteboard-transport/src/runtime.rs` | One session owner, bounded UI commands, immutable views, local-preview transport |
| `crates/whiteboard-transport/src/persistence.rs` | Exclusive instance lock and atomic durable identity/profile/clock metadata |
| `crates/whiteboard-app` | Native desktop canvas and controls |
| `examples/stream_probe.rs` | Real SDK reliable/unreliable protocol probe |
| `tests/fixtures` | Swift-generated bytes independently verified by Kotlin |

Both proto copies are compared at build time; prost generates from the existing
Android schema using pinned, vendored protoc. Runtime protocol is **5**, board
`demo`, logical size `3840 × 2160`. The namespace `ditto.whiteboard.v4` and
`WBS4`/`WBD4` magic intentionally retain their historical names. Snapshot history
uses the apps' trusted-credentials model; it is not a signed author log.

## Verify

From the repository root, without credentials:

```sh
python3 whiteboard-rust/scripts/check-harness.py
cargo fmt --manifest-path whiteboard-rust/Cargo.toml --all -- --check
cargo clippy --manifest-path whiteboard-rust/sdk-free/Cargo.toml \
  --workspace --all-targets --locked --no-default-features -- -D warnings
cargo test --manifest-path whiteboard-rust/sdk-free/Cargo.toml \
  --workspace --locked --no-default-features
cargo build --manifest-path whiteboard-rust/sdk-free/Cargo.toml \
  --locked -p whiteboard-app
```

The tests include egui rendering and all tools, deterministic conflict ordering,
clear/erase geometry, canonical bytes, corrupt/malformed input, restart safety,
queue bounds, deadlines, contention, missing operations, reciprocal repair, and
ten-peer fake-network convergence. They do not substitute for SDK-backed tests.

Regenerate and cross-check fixtures on macOS with Swift and a JDK, after the Cargo
step installs protoc:

```sh
python3 whiteboard-rust/scripts/export-fixtures.py
python3 whiteboard-rust/scripts/verify-kotlin-fixtures.py
```

These scripts build unchanged platform source copies in temporary directories.
They download SwiftProtobuf/Gradle dependencies and do not require credentials or
an Android SDK. Compare the resulting fixtures before committing changes.

The `Rust verification` workflow runs the pure checks and both fixture producers.
Its separate SDK job builds, tests, and lints the real SDK feature; it now requires
CodeArtifact credentials and fails on dependency, authentication, or compilation
errors. CI authentication still needs to be configured. Commit the generated main
`Cargo.lock` after the first successful SDK build and require that job to pass
before considering networking validated.
