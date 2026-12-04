# Rust SDK integration contract and evidence

Updated 2026-12-04 at the user's request to build against the latest main nightly.
Both `dittolive-ditto` and `dittolive-ditto-base` now target exactly
`5.4.0-dev-nightly.20261204.3482` with `preview-datastreams` from the explicit
`ditto-ca` CodeArtifact registry. No local source override is configured.

## Main nightly build attempt (2026-12-04)

- Latest main nightly publisher: [run 47263866683](https://github.com/getditto/ditto/actions/runs/47263866683),
  main revision `b24f833b22f7b383853ab60b147d68615ee9ced1`.
- [Rust publishing succeeded](https://github.com/getditto/ditto/actions/runs/47264293673/job/144816612253)
  for `5.4.0-dev-nightly.20261204.3482`, release revision
  `e290306bb75cdf9288c5e7ce399c2be4721b54c5`. This nightly was published internally,
  without promotion to crates.io.
- The manifest at that release revision declares Rust MSRV **1.91**, matching the
  example's pinned toolchain, and exposes `preview-datastreams`.
- `cargo build --manifest-path whiteboard-rust/Cargo.toml -p whiteboard-app --features ditto`
  reaches the named registry but fails with **no token found for `ditto-ca`**.
  This shell has no AWS credentials or configured profiles. SDK compilation,
  lockfile generation, API reconciliation and runtime validation remain pending
  authentication. See the README for token setup and the retry command.

The remaining evidence below was recorded on 2026-11-17 for the original
unpublished stable `=5.4.0` target; it does not validate the selected nightly.

## Evidence

- [Official Rust install guide](https://docs.ditto.live/sdk/latest/install-guides/rust)
  identifies the crate and exact-version dependency guidance.
- [Official Rust compatibility map](https://docs.ditto.live/sdk/latest/compatibility/rust)
  currently documents Rust 1.91.0 for v5.0.x, not a 5.4 artifact. The example pins
  **provisional** Rust 1.91.0, eframe 0.33.0, Tokio 1.48.0, prost 0.14.1, and
  vendored protoc 3.2.0. Their SDK-free build passes. Reconcile with 5.4's actual
  MSRV, native binaries, linker/rpath/signing requirements and platform matrix
  when published. SDK-backed macOS, Linux and radios remain unverified.
- [Public Data Streams guide](https://docs.ditto.live/sdk/latest/sync/data-streams)
  supplies behavioral guidance; Kotlin callback ownership APIs are not Rust APIs.
- Available local source was inspected read-only at monorepo revision
  `ae7ff8d2981da4568440352f56ba49dfa43a5b23`. Its Rust package manifest identifies
  **5.3.0-dev**, so it is evidence for provisional mappings, not verified 5.4.
  Relevant paths relative to that monorepo are
  `sdks/rust/dittolive-ditto/src/{ditto,ditto/init,presence,transport,preview}` and
  `crates/dittolive-ditto-base/src/datastreams/`. Nothing here builds against or
  requires that checkout.

## Adapter mappings to confirm against 5.4

All SDK calls are confined to `crates/whiteboard-transport/src/sdk.rs` (and the
SDK-feature probe that uses this adapter). Domain/recovery/session code owns no
SDK handles.

| Concern | Mapping evidenced in 5.3.0-dev; assumed for 5.4 |
|---|---|
| Initialize | `DittoConfig::new(database, DittoConfigConnect::SmallPeersOnly { private_key: None }).with_persistence_directory(path)`; set `system_parameters["network_enable_ngn"]` and `["replication_over_ngn"]` before `Ditto::open_sync(config)` |
| License | `set_offline_only_license_token(&license)` before starting sync |
| LAN | Mutate the existing `update_transport_config`; enable LAN, disable BLE/AWDL/Wi-Fi Aware; do not replace unrelated configuration |
| Start/pause | `ditto.sync().start()` / `.stop()` |
| Identity / discovery | `presence().graph().local_peer.peer_key`; retained `register_observer` publishing bounded remote key sets |
| Bind | `datastreams().bind_topic(topic).reliability(...).finish_with(callback, Blocking::FIXME)`; retain both `Acceptor<()>` handles |
| Candidate | Owned `StreamCandidate<NoArguments>`; `.open(receive_callback)` consumes it; `peer_pubkey()` identifies the remote. No translated Kotlin `take()` call |
| Connect | `.connect(PeerPubkey, topic).reliability(...).timeout_ms(10_000).on_receive_factory(...).finish_async().await` |
| Receive | `Inbound` callback payload is copied to owned bytes after a length check; short bounded enqueue only, with no decoding/await on driver threads |
| Send | `max_send_size()` for every actual encoded frame; `.message(Payload::from(bytes)).send()` yields owned `SendHandle`; `changed().await` reaches a terminal status; only `Sent` counts as transport completion |
| Unknown / timeout | `Unknown` is terminal/indeterminate; close/reconnect and reconcile instead of repeatedly awaiting or assuming remote application processing |
| Cancellation | Dropping the connect future cancels; send `.cancel()` is best effort and cannot retract received bytes |
| Closure | `.closed()` only observes. `stream.close(())` drops the last owner and yields a future for closure. No detached stream owners or Swift/Kotlin close translations |
| Teardown | Close admission, reject stale generation/inbox tasks, cancel presence, drop acceptors, abort/join connect and send workers, drop streams, stop sync, `Ditto::close(self)` |
| Runtime | Tokio multithread runtime; inspected endpoint FFI uses Send + Sync handles. SDK-feature compile assertions check Ditto, Endpoint and Stream threading; confirmation against 5.4 is pending |
| Compression | Disabled. Only enable after confirming the selected SDK's builder API and negotiation; framing and hashes must remain unchanged |

Lifecycle generations protect pause/resume and shutdown; per-peer inbox identity
also prevents a canceled connection's completion from reinstalling an old stream
after reconnect. Status events carry their generation. The lower sorted peer key
initiates both topics; the shared stream sends and receives in both directions.
Presence is discovery; only an installed state stream triggers Hello. Periodic
Hello re-advertisement repairs the initial binding-side message race.

Reliable in/out queues are bounded to 64 frames and 2 MiB per peer; live lanes
retain at most two frames with drop-oldest behavior. Queue overflow and failed or
indeterminate sends break that peer's streams and repair via Hello/snapshots.
Final snapshot decoding runs off ingress threads, and the session's durable
admission must succeed before advertising its digest or acknowledging hydration.

## Commands executed and results

Host: arm64 macOS 27.2.1, Rust/Cargo 1.91.0.

| Command (from repository root) | Result |
|---|---|
| `cargo build --manifest-path whiteboard-rust/Cargo.toml -p whiteboard-app --features ditto` | **Pending** at dependency resolution: `failed to select a version for the requirement dittolive-ditto = "=5.4.0"`; registry candidates include `5.3.0-preview.1`. No Rust SDK adapter code was compiled |
| Same command with `--offline` | Also failed at resolution; cached registry initially offered 5.2.0 |
| `cargo test --manifest-path whiteboard-rust/Cargo.toml --workspace --features ditto --offline` | Same unpublished dependency blocks resolution; SDK tests/probe pending |
| SDK-free workspace tests / build / clippy / fmt | Passed; exact commands in README, checked-in harness lockfile |
| Swift fixture exporter | Passed with SwiftProtobuf 1.38.1, using the Xcode-matched macOS SDK |
| Kotlin fixture verifier | Passed with Kotlin 2.3.21, using unchanged domain/protocol and the shared schema; no Android SDK needed |

Initial fixture exporter attempts exposed a local Swift compiler/SDK selection
mismatch and an incompatible old SwiftProtobuf version. The exporter now selects
Xcode's SDK and pins the Apple lockfile's SwiftProtobuf version. A profile fixture
filename collision was corrected before recording passing fixture checks.

## Probe and release gate

When 5.4 resolves, first correct any changed mappings, native dependencies or
threading constraints in this adapter, then generate and commit the main
`Cargo.lock`. If an explicit 5.4 prerelease is supplied, change both exact SDK
coordinates together, record that artifact here and regenerate the lockfile;
restore both to `=5.4.0` for release. A local source override must be explicit,
5.4-based, and documented; never commit a developer-specific absolute path.

Run the real probe in two terminals, with dedicated matching credentials:

```sh
cd whiteboard-rust
cargo run --locked -p whiteboard-transport --features ditto --example stream_probe -- \
  --env ../.env --data-dir /tmp/wb-probe-a
cargo run --locked -p whiteboard-transport --features ditto --example stream_probe -- \
  --env ../.env --data-dir /tmp/wb-probe-b
```

Each side must print distinct peer keys and receipt of at least three validated
reliable Hello and unreliable preview frames. The probe uses valid `wb_state`
and `wb_live` protocol frames. For an Apple or Android peer, draw several gestures
for at least three seconds so it emits both previews and state updates. The
probe profile and preview may appear briefly on that board. Probe success proves byte exchange, not full
board convergence. All SDK-backed scenarios remain **pending**, including send
completion/closure behavior, two independently identified processes, mixed SDK
versions, maximum send size, cancellation and teardown. Follow `ACCEPTANCE.md`
for board-level acceptance and record device/version/digest evidence there.
