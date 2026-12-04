# Rust whiteboard acceptance

Status recorded 2026-11-17. Tests are deliberately divided by evidence:

- **Passed:** SDK-free desktop build; egui headless rendering of every tool;
  session/reducer/protocol/recovery/persistence checks; ten-peer fake-network
  convergence; Swift-produced canonical/protobuf/snapshot/digest fixtures
  independently verified with the Kotlin implementation.
- **Pending:** native window/pointer usability rehearsal; exact SDK 5.4 build and
  threading/native-library checks; real two-Rust probe; Rust ↔ Apple/Android
  sessions; measured transport performance, radios, shutdown and suspension.

The following procedure becomes executable when `SDK_CONTRACT.md`'s SDK gate
passes. Keep credentials out of screenshots, logs and committed test data.
Use the root `.env` only through explicit `--env ../.env`, a different locked data
directory for every simultaneous Rust process, and the same dedicated credentials
on all peers. Apple/Kotlin remain at 5.2.0. Rust targets 5.4.0. Record exact SDK,
OS, hardware, peer keys, operation counts, digests, timing, and outcome.

| Scenario | Procedure and required evidence | Current result |
|---|---|---|
| No credentials | Unset both variables, run the SDK-free README command. Exercise pen/dot, line, rectangle, ellipse, all text fonts/sizes, erase, clear/cancel, palette/profile persistence, hand/pan and zoom. Banner explains local preview; people contains self; board is empty after restart | Headless canvas/tools passed; native interaction pending |
| Two Rust processes | Run the two distinct-directory commands from README. Confirm different keys and equal digests. Draw from each simultaneously; verify both live directions and eventual committed state | Pending SDK |
| Raw topic probe | Run both `stream_probe` commands. Both sides must report >=3 valid reliable Hello and unreliable preview frames. Test a probe against Apple and Android separately using matching topics/credentials | Pending SDK |
| Rust ↔ Apple | Draw all six tools, change profiles, erase part of a stroke, clear, then restart one process while the other stays open. Compare object geometry, Unicode text, names, counts and digests | Pending SDK |
| Rust ↔ Android | Repeat the preceding scenario on Android, including a late join after 100 operations | Pending SDK |
| Mixed three peers | Two peers edit concurrently while the third joins. Clear concurrently with stroke/erase/text. Equal final digests and visible state are required | Pending SDK |
| Missing middle / conflicts | In the SDK-free test, peers share highest sequence but lack a middle operation, and receive conflicting same-id content. Require canonical winner and reciprocal repair. Repeat with instrumented process traffic when SDK is usable | Fake network passed; SDK pending |
| Loss / saturation / corrupt transfer | Drop live frames; no permanent divergence. Stall one peer and saturate reliable queues; other peers continue. Corrupt snapshot data; accepted local state remains. Reconnect and require equal digests | Core/fake checks passed; SDK pending |
| Busy hydration | Start several late joiners at once. One global hydration slot; busy refusals do not consume failure retries. No retry churn; all peers eventually match. Bound inactivity, transfer, and finalization lifetime | Ten-peer contention/deadline checks passed; SDK pending |
| Pause/resume and focus | Explicit pause closes streams, bindings, observer and retry tasks while keeping the board. Draw locally; resume and reconcile. Merely switching window focus keeps networking active | Recovery/headless pause passed; native SDK lifecycle pending |
| Restart-safe clocks | Restart against a surviving peer using the same directory. Observe remote Lamport advances, then publish a local operation; sequence and Lamport must exceed reservations. A second process sharing the directory fails clearly | File/clock checks passed; SDK identity persistence pending |
| Shutdown/cancellation | Close during connect, pending send, hydration and finalization. No stale tasks may reinstall streams; observer/acceptors/resources are released and subsequent reuse of the directory succeeds | Source implemented; SDK teardown pending |
| Five-to-ten peers | At 512 visible objects, record preview latency, hydration duration and UI responsiveness during simultaneous edits. Include a slow peer and reconnects. Do not infer radio or latency claims from API send completion | Fake convergence passed; measured rehearsal pending |

Run pure checks with the locked SDK-free workspace, then run real SDK checks:

```sh
cd whiteboard-rust
cargo build --locked -p whiteboard-app --features ditto
cargo test --workspace --all-targets --locked --features ditto
cargo clippy --workspace --all-targets --locked --features ditto -- -D warnings
```

The main lockfile is intentionally absent until the exact SDK resolves. First
publication validation generates it without `--locked`, corrects provisional API
mappings, then commits it and reruns locked checks. Do not mark real collaboration
passed based on fixture equality, fake networking, or an SDK availability notice.
