# Testing

## Rust example

The Rust desktop example has a separately resolvable, locked SDK-free workspace:

```bash
python3 whiteboard-rust/scripts/check-harness.py
cargo fmt --manifest-path whiteboard-rust/Cargo.toml --all -- --check
cargo clippy --manifest-path whiteboard-rust/sdk-free/Cargo.toml \
  --workspace --all-targets --locked --no-default-features -- -D warnings
cargo test --manifest-path whiteboard-rust/sdk-free/Cargo.toml \
  --workspace --locked --no-default-features
```

Checks include a headless egui canvas, all drawing tools, canonical Swift/Kotlin
fixtures, reducer order/conflicts, snapshot corruption/deadlines/busy contention,
bounded queues, durable clock reservations and ten-peer fake-network convergence.
The [Rust README](../whiteboard-rust/README.md) documents fixture regeneration and
desktop builds. `.github/workflows/rust.yml` runs these checks without credentials.
Its separate SDK job builds, tests, and lints the pinned main nightly from
CodeArtifact. Registry authentication must be configured; dependency,
authentication, and compilation errors fail the job.

The Rust SDK adapter and probe are implemented but compilation remains pending
CodeArtifact authentication and API reconciliation. No real Rust ↔ Apple/Android convergence, radio or latency
claim follows from pure tests. Record those results in the
[Rust acceptance matrix](../whiteboard-rust/ACCEPTANCE.md), using the
[SDK contract](../whiteboard-rust/SDK_CONTRACT.md) for pending API/native checks.

Whiteboard keeps the existing lightweight manual dependency container and uses
fakes at its `WhiteboardTransport` seam. The test stack is JUnit 4,
coroutines-test, Robolectric, Compose UI testing, Compose Preview Screenshot
Testing.

## Host-side verification

Run the same gate as CI:

```bash
cd whiteboard
./gradlew \
  :app:testDebugUnitTest \
  :app:lintDebug \
  :app:bundleRelease \
  :app:compileDebugAndroidTestKotlin \
  :app:validateDebugScreenshotTest
```

Local JVM tests cover reducer convergence, operation gaps, protocol identity and
limits, snapshot assembly, viewport math, preview behavior, diagnostics,
presence layout, and ten-peer convergence. Executed Robolectric Compose tests
cover onboarding state restoration, confirmation, adaptive control reachability,
and connected-people semantics. Screenshot declarations span 400, 610, and
900 dp widths with 400, 500, and 1000 dp heights, plus dark theme and 1.5× font
scale. They also cover profile editing, both permission states, connected people,
and Troubleshooting on representative phone, landscape, and tablet windows.

Screenshot references are committed and CI validates every render. References
are canonical to the CI runner (Ubuntu): Skia and font anti-aliasing differ
enough across operating systems that references rendered on macOS fail CI
validation. When an intentional UI change occurs, dispatch the
**Android verification** workflow with `update_screenshots=true`, download the
`screenshot-references` artifact, inspect every changed image, and commit the
approved references. Do not regenerate references locally.

## Apple verification

Both platforms pin their public Ditto SDK to stable `5.2.0`. Run the Swift
package tests on macOS, including WhiteboardKit's real SDK transport integration
tests:

```bash
cd whiteboard-apple/Packages/WhiteboardCore
swift test
cd ../..
bash scripts/test_whiteboard_kit.sh
```

The WhiteboardKit helper builds tests, ad-hoc signs the downloaded SDK's local
build copy, then runs tests. The public macOS framework is unsigned; plain
`swift test` can fail to load it. Xcode app builds sign embedded frameworks
automatically.

Generate the Xcode project, then run app unit and UI tests on an installed iOS
simulator (substitute an available simulator name):

```bash
cd whiteboard-apple
xcodegen generate
xcodebuild -project Whiteboard.xcodeproj -scheme Whiteboard \
  -destination 'platform=iOS Simulator,name=iPhone 17 Pro' test
xcodebuild -project Whiteboard.xcodeproj -scheme WhiteboardTests \
  -destination 'platform=macOS' test
xcodebuild -project Whiteboard.xcodeproj -scheme Whiteboard \
  -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO build
```

## Physical-device acceptance

Host tests cannot certify nearby radios or end-to-end latency. Before a public
demo, use at least two physical devices and verify:

- permission rationale, denial, retry, permanent-denial Settings recovery, and
  local-preview fallback;
- discovery over LAN plus either Wi-Fi Aware or Bluetooth LE;
- simultaneous drawing and deterministic convergence for every tool;
- clear, eraser, profile edits, and incompatible protocol handling;
- late join, dropped/reconnected state stream, negative snapshot acknowledgment,
  process death, and snapshot retry;
- Troubleshooting peer removal and bounded error reporting.

The final rehearsal should use five to ten devices. Record frame timing at the
512-visible-object safety limit, p95 preview latency, and 512-object hydration time
rather than treating unmeasured targets as passed.

## Adding tests

- Put pure domain/protocol/session tests in `app/src/test`.
- Use a fake `WhiteboardTransport`; do not require live Ditto credentials in
  host tests or CI.
- Put system permission/radio and true multi-device tests in `app/src/androidTest`.
- Prefer semantic matchers in Compose tests and include state restoration for
  user-entered or dialog state.
- Every protocol limit or recovery fix needs a regression test reproducing the
  rejected input or lost-message shape.

## Peer ping checks

The host suites include `PeerPingTests` (Swift) and `PeerPingTest` (Kotlin): a
shared byte-order fixture, a valid echo, corruption in both sequence and padding,
truncation, failure propagation and cancellation. `PeerPingCardTest` exercises
selection, successful results, partial timeout results, cancellation and disabled
local-preview controls. Kotlin responder tests cover idle expiry, message/size
limits, cancellation and disconnect/send failure containment. Run them with the package/JVM
commands above. Apple SDK-backed transport tests additionally exercise repeated
ping runs in both directions and board traffic after ping.

Before shipping, perform these checks with an Apple device and Android device:

1. Run five pings Apple → Android and Android → Apple. Each run should show five
   verified echoes and nonnegative RTTs, with the correct target peer key.
2. Draw while pinging. Both boards should continue receiving reliable operations
   and live previews. Repeat the run and reverse direction without restarting.
3. Cancel a run, navigate away, and background either app. No ping stream should
   remain active; returning to the foreground should allow a fresh run.
4. Stop the remote app during a run. Expect closure or a response timeout, with
   no successful RTT for the unacknowledged request.
5. Try a peer running an older build without the `ping` topic. It should report a
   connection failure, not a successful sample or an endless spinner.
6. Verify local-preview and no-peer states explain why ping cannot run.

For controlled fault injection, use a responder that returns a changed/truncated
payload or deliberately withholds its echo. Expect mismatch or a five-second
response timeout, respectively. The tool's wire format and limits are documented
in [Peer ping](PEER_PING.md).
