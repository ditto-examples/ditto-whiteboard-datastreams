use super::{
    persistence::Instance,
    recovery::{Action, Recovery},
    runtime::*,
};
use prost::Message;
use std::{collections::VecDeque, thread, time::Duration};
use whiteboard_core::{
    protocol,
    wire::{self, envelope::Payload},
    *,
};
fn session(peer: &str) -> Session {
    Session::new(Clock::new(peer.into(), 0, 0, Box::new(MemoryReservations)).unwrap())
}
fn profile(peer: &str) -> Profile {
    Profile {
        peer_key: peer.into(),
        display_name: "Artist".into(),
        color_argb: PALETTE[1],
    }
}
fn clear(peer: &str, seq: u64, lamport: u64) -> Operation {
    Operation::Clear {
        id: OperationId {
            sender_peer_key: peer.into(),
            sender_sequence: seq,
        },
        stamp: Stamp {
            lamport,
            peer_key: peer.into(),
            sender_sequence: seq,
        },
    }
}
fn frame(peer: &str, payload: Payload) -> Vec<u8> {
    protocol::envelope(peer, 1, 1, payload).encode_to_vec()
}
fn begin(peer: &str, id: &str, b: &[u8]) -> Vec<u8> {
    frame(
        peer,
        Payload::SnapshotBegin(wire::SnapshotBegin {
            transfer_id: id.into(),
            chunk_count: 1,
            byte_count: b.len() as u64,
            sha256: protocol::sha256(b).to_vec(),
        }),
    )
}
fn ack(actions: &[Action]) -> Option<wire::SnapshotAck> {
    actions.iter().find_map(|a| match a {
        Action::Send { bytes, .. } => {
            let e = wire::Envelope::decode(bytes.as_slice()).unwrap();
            if let Some(Payload::SnapshotAck(a)) = e.payload {
                Some(a)
            } else {
                None
            }
        }
        _ => None,
    })
}
fn complete(
    r: &mut Recovery,
    s: &mut Session,
    peer: &str,
    id: &str,
    bytes: Vec<u8>,
    now: u64,
) -> Vec<Action> {
    r.receive(
        peer,
        &frame(
            peer,
            Payload::SnapshotChunk(wire::SnapshotChunk {
                transfer_id: id.into(),
                index: 0,
                data: bytes,
            }),
        ),
        s,
        now,
    )
    .unwrap();
    r.receive(
        peer,
        &frame(
            peer,
            Payload::SnapshotEnd(wire::SnapshotEnd {
                transfer_id: id.into(),
            }),
        ),
        s,
        now,
    )
    .unwrap();
    for _ in 0..1000 {
        let a = r.tick(s, now + 1);
        if ack(&a).is_some() {
            return a;
        }
        thread::yield_now();
    }
    panic!("Finalization did not complete")
}
#[test]
fn durable_clocks_identity_profile_and_exclusive_directory() {
    let dir = tempfile::tempdir().unwrap();
    let instance = Instance::open(dir.path()).unwrap();
    assert!(Instance::open(dir.path()).is_err());
    let peer = instance.preview_key();
    let mut clock = Clock::new(peer.clone(), 0, 0, instance.reservations(&peer)).unwrap();
    let (id, _) = clock.next_stamp().unwrap();
    clock.observe(&[clear("remote", 1, 1_000_000)]).unwrap();
    let p = profile(&peer);
    instance.save_profile(p.clone()).unwrap();
    drop(clock);
    drop(instance);
    let instance = Instance::open(dir.path()).unwrap();
    assert_eq!(instance.preview_key(), peer);
    assert_eq!(instance.profile(&peer), p);
    let (seq, lam) = instance.clocks(&peer);
    let mut clock = Clock::new(peer.clone(), seq, lam, instance.reservations(&peer)).unwrap();
    let (next, stamp) = clock.next_stamp().unwrap();
    assert!(next.sender_sequence > id.sender_sequence);
    assert!(stamp.lamport > 1_000_000);
    assert_eq!(instance.clocks("another-sdk-identity"), (0, 0));
}
#[test]
fn corrupt_metadata_does_not_reset_operation_identity() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("metadata.json"), "bad").unwrap();
    assert!(Instance::open(dir.path()).is_err());
}
#[test]
fn drop_oldest_live_queue_stays_bounded() {
    let q = DropOldest::new(2);
    q.push(1);
    q.push(2);
    q.push(3);
    assert_eq!(q.pop(), Some(2));
    assert_eq!(q.pop(), Some(3));
    assert_eq!(q.pop(), None);
}
#[test]
fn snapshot_busy_does_not_displace_holder() {
    let mut s = session("local");
    let mut r = Recovery::new(profile("local"));
    r.connected("a", &s, 0);
    r.connected("b", &s, 0);
    let bytes = protocol::snapshot([&clear("a", 1, 1)].into_iter()).unwrap();
    r.receive("a", &begin("a", "a-transfer", &bytes), &mut s, 0)
        .unwrap();
    let actions = r
        .receive("b", &begin("b", "b-transfer", &bytes), &mut s, 1)
        .unwrap();
    assert!(ack(&actions).unwrap().busy);
    assert!(r.hydrating("a"));
    assert!(!r.hydrating("b"));
}
#[test]
fn snapshot_ack_follows_application_and_preserves_local_history() {
    let mut s = session("local");
    s.apply(&[clear("local", 1, 1)]).unwrap();
    let mut r = Recovery::new(profile("local"));
    r.connected("a", &s, 0);
    let bytes = protocol::snapshot([&clear("a", 1, 2)].into_iter()).unwrap();
    r.receive("a", &begin("a", "x", &bytes), &mut s, 0).unwrap();
    let op = clear("a", 2, 3);
    r.receive("a", &protocol::encode_operation(&op).unwrap(), &mut s, 1)
        .unwrap();
    assert_eq!(s.log.operations.len(), 1);
    let actions = complete(&mut r, &mut s, "a", "x", bytes, 2);
    assert!(ack(&actions).unwrap().accepted);
    assert_eq!(s.log.operations.len(), 3);
    assert!(!r.hydrating("a"));
}
#[test]
fn corrupt_snapshot_does_not_mutate_accepted_state() {
    let mut s = session("local");
    s.apply(&[clear("local", 1, 1)]).unwrap();
    let digest = s.log.digest();
    let mut r = Recovery::new(profile("local"));
    r.connected("a", &s, 0);
    let bytes = protocol::snapshot([&clear("a", 1, 2)].into_iter()).unwrap();
    r.receive("a", &begin("a", "x", &bytes), &mut s, 0).unwrap();
    let mut corrupt = bytes;
    corrupt[0] ^= 1;
    let a = complete(&mut r, &mut s, "a", "x", corrupt, 1);
    assert!(!ack(&a).unwrap().accepted);
    assert_eq!(s.log.digest(), digest);
}
#[test]
fn failed_clock_reservation_refuses_hydration_ack() {
    struct Fail;
    impl Reservations for Fail {
        fn reserve(&mut self, _: u64, _: u64) -> anyhow::Result<()> {
            anyhow::bail!("disk full")
        }
    }
    let mut s = Session::new(Clock::new("local".into(), 0, 0, Box::new(Fail)).unwrap());
    let mut r = Recovery::new(profile("local"));
    r.connected("a", &s, 0);
    let bytes = protocol::snapshot([&clear("a", 1, 2)].into_iter()).unwrap();
    r.receive("a", &begin("a", "x", &bytes), &mut s, 0).unwrap();
    let a = complete(&mut r, &mut s, "a", "x", bytes, 1);
    assert!(!ack(&a).unwrap().accepted);
    assert!(s.log.operations.is_empty());
}
#[test]
fn hydration_buffers_are_bounded_and_other_peers_continue() {
    let mut s = session("local");
    let mut r = Recovery::new(profile("local"));
    r.connected("a", &s, 0);
    r.connected("b", &s, 0);
    let bytes = protocol::snapshot([&clear("a", 1, 1)].into_iter()).unwrap();
    r.receive("a", &begin("a", "x", &bytes), &mut s, 0).unwrap();
    for seq in 1..=64 {
        r.receive(
            "a",
            &protocol::encode_operation(&clear("a", seq, seq)).unwrap(),
            &mut s,
            1,
        )
        .unwrap();
    }
    assert!(r
        .receive(
            "a",
            &protocol::encode_operation(&clear("a", 65, 65)).unwrap(),
            &mut s,
            1
        )
        .is_err());
    r.receive(
        "b",
        &protocol::encode_operation(&clear("b", 1, 100)).unwrap(),
        &mut s,
        1,
    )
    .unwrap();
    assert_eq!(s.log.operations.len(), 1);
}
#[test]
fn deadlines_pause_and_late_frames_release_hydration() {
    let mut s = session("local");
    let mut r = Recovery::new(profile("local"));
    r.connected("a", &s, 0);
    let bytes = protocol::snapshot([&clear("a", 1, 1)].into_iter()).unwrap();
    r.receive("a", &begin("a", "x", &bytes), &mut s, 0).unwrap();
    let a = r.tick(&mut s, 30_001);
    assert!(!ack(&a).unwrap().accepted);
    assert!(!r.hydrating("a"));
    r.receive("a", &begin("a", "y", &bytes), &mut s, 30_002)
        .unwrap();
    r.pause();
    assert!(!r.hydrating("a"));
    assert!(r
        .receive(
            "a",
            &protocol::encode_operation(&clear("a", 2, 2)).unwrap(),
            &mut s,
            30_003
        )
        .is_err());
}
#[test]
fn hello_race_readvertises_and_reliable_chunks_reassemble() {
    let mut s = session("local");
    let mut r = Recovery::new(profile("local"));
    assert_eq!(r.connected("a", &s, 0).len(), 1);
    assert!(!r.tick(&mut s, 1001).is_empty());
    let op = clear("a", 1, 1);
    let bytes = protocol::encode_operation(&op).unwrap();
    let c = wire::ReliableChunk {
        transfer_id: "x".into(),
        chunk_count: 1,
        byte_count: bytes.len() as u64,
        sha256: protocol::sha256(&bytes).to_vec(),
        index: 0,
        data: bytes,
    };
    r.receive("a", &frame("a", Payload::ReliableChunk(c)), &mut s, 0)
        .unwrap();
    assert_eq!(s.log.operations.len(), 1);
}
struct Node {
    s: Session,
    r: Recovery,
}
/// Full mesh fake network preserves each sender/receiver reliable order. Tick time is explicit.
fn converge(nodes: &mut [Node], ticks: usize) {
    let mut messages = VecDeque::new();
    for i in 0..nodes.len() {
        for j in 0..nodes.len() {
            if i == j {
                continue;
            }
            let peer = nodes[j].s.clock.peer.clone();
            let n = &mut nodes[i];
            for a in n.r.connected(&peer, &n.s, 0) {
                messages.push_back((i, a));
            }
        }
    }
    for tick in 0..ticks {
        let now = tick as u64 * 20;
        for (i, n) in nodes.iter_mut().enumerate() {
            for a in n.r.tick(&mut n.s, now) {
                messages.push_back((i, a));
            }
        }
        let count = messages.len();
        for _ in 0..count {
            let (from, a) = messages.pop_front().unwrap();
            match a {
                Action::Send { peer, bytes } => {
                    let to = nodes.iter().position(|n| n.s.clock.peer == peer).unwrap();
                    let sender = nodes[from].s.clock.peer.clone();
                    let n = &mut nodes[to];
                    for a in n.r.receive(&sender, &bytes, &mut n.s, now).unwrap() {
                        messages.push_back((to, a));
                    }
                }
                Action::Reconnect { reason, .. } => panic!("Unexpected recovery failure: {reason}"),
            }
        }
        if tick > 5
            && nodes
                .iter()
                .all(|n| n.s.log.digest() == nodes[0].s.log.digest())
        {
            return;
        }
        thread::sleep(Duration::from_micros(100));
    }
    panic!("Fake peers did not converge")
}
#[test]
fn ten_peers_busy_contention_and_reciprocal_missing_middle_repair() {
    let mut nodes: Vec<_> = (0..10)
        .map(|i| {
            let peer = format!("p{i}");
            let mut s = session(&peer);
            s.apply(&[clear(&peer, 1, 1), clear(&peer, 3, 3)]).unwrap();
            Node {
                s,
                r: Recovery::new(profile(&peer)),
            }
        })
        .collect();
    nodes[0].s.apply(&[clear("p0", 2, 2)]).unwrap();
    converge(&mut nodes, 2000);
    assert!(nodes.iter().all(|n| n.s.log.operations.len() == 21));
}
#[test]
fn reconnect_restores_history_and_corrects_conflicting_ids() {
    let mut a = session("a");
    let mut b = session("b");
    a.apply(&[clear("a", 1, 1)]).unwrap();
    b.apply(&[clear("a", 1, 2), clear("b", 1, 3)]).unwrap();
    let mut nodes = vec![
        Node {
            s: a,
            r: Recovery::new(profile("a")),
        },
        Node {
            s: b,
            r: Recovery::new(profile("b")),
        },
    ];
    converge(&mut nodes, 500);
    for n in &mut nodes {
        n.r.pause();
    }
    nodes[0].s.apply(&[clear("a", 2, 4)]).unwrap();
    converge(&mut nodes, 500);
    assert_eq!(nodes[1].s.log.operations.len(), 3);
}
#[test]
fn all_drawing_tools_produce_valid_interoperable_operations() {
    for tool in [
        Tool::Pen,
        Tool::Line,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Text,
        Tool::Eraser,
    ] {
        let g = Gesture {
            tool,
            points: vec![Point::new(10, 20), Point::new(100, 200)],
            color: PALETTE[0],
            text: "Hello 🎨".into(),
            size: 48,
            font: TextFont::Rounded,
            id: "g".into(),
        };
        let mut s = session("a");
        let (id, stamp) = s.clock.next_stamp().unwrap();
        let op = g.operation(id, stamp).unwrap();
        op.validate(None).unwrap();
        s.apply(&[op]).unwrap();
    }
}

#[test]
fn admission_includes_self_deduplicates_and_limits_to_ten() {
    let keys: Vec<_> = (0..12).map(|i| format!("p{i:02}")).collect();
    let first = crate::admission::admitted("p00", keys.clone().into_iter());
    assert_eq!(first.len(), 9);
    assert!(!first.contains("p00"));
    assert!(!first.contains("p10"));
    assert!(crate::admission::admitted("p11", keys.into_iter()).is_empty());
    assert!(crate::admission::initiates("a", "b"));
    assert!(!crate::admission::initiates("b", "a"));
    assert!(crate::admission::retry_delay("a", u32::MAX) < Duration::from_millis(30_251));
}

#[test]
fn reliable_assembly_count_bytes_ids_and_inactivity_are_bounded() {
    let mut s = session("local");
    let mut recovery = Recovery::new(profile("local"));
    recovery.connected("a", &s, 0);
    let chunk = |id: String, byte_count: u64| {
        frame(
            "a",
            Payload::ReliableChunk(wire::ReliableChunk {
                transfer_id: id,
                chunk_count: 2,
                byte_count,
                sha256: vec![0; 32],
                index: 0,
                data: vec![1],
            }),
        )
    };
    for i in 0..4 {
        recovery
            .receive("a", &chunk(format!("transfer-{i}"), 2), &mut s, 0)
            .unwrap();
    }
    assert!(recovery
        .receive("a", &chunk("fifth".into(), 2), &mut s, 0)
        .is_err());
    let actions = recovery.tick(&mut s, 10_001);
    assert!(actions
        .iter()
        .any(|a| matches!(a, Action::Reconnect { .. })));
    assert!(recovery
        .receive(
            "a",
            &chunk("big".into(), protocol::RELIABLE_LIMIT as u64 + 1),
            &mut s,
            10_002
        )
        .is_err());
    assert!(recovery
        .receive("a", &chunk("x".repeat(129), 2), &mut s, 10_002)
        .is_err());
}

#[test]
fn env_parse_errors_never_echo_credentials() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("credentials.env");
    std::fs::write(&path, "DITTO_LICENSE=\"super-secret\n").unwrap();
    let result = crate::config::Config::from_args(
        ["--env".into(), path.to_string_lossy().into_owned()].into_iter(),
    );
    let error = result.err().expect("Malformed file must fail").to_string();
    assert!(error.contains("valid quoting"));
    assert!(!error.contains("super-secret"));
}

#[test]
fn snapshot_finalization_gets_its_own_ninety_second_deadline() {
    let mut s = session("local");
    let mut r = Recovery::new(profile("local"));
    r.connected("a", &s, 0);
    let bytes = protocol::snapshot([&clear("a", 1, 1)].into_iter()).unwrap();
    let chunks: Vec<_> = bytes
        .chunks(bytes.len().div_ceil(11))
        .map(|p| p.to_vec())
        .collect();
    assert_eq!(chunks.len(), 11);
    let header = frame(
        "a",
        Payload::SnapshotBegin(wire::SnapshotBegin {
            transfer_id: "x".into(),
            chunk_count: 11,
            byte_count: bytes.len() as u64,
            sha256: protocol::sha256(&bytes).to_vec(),
        }),
    );
    r.receive("a", &header, &mut s, 0).unwrap();
    for (index, data) in chunks.into_iter().enumerate() {
        let chunk = frame(
            "a",
            Payload::SnapshotChunk(wire::SnapshotChunk {
                transfer_id: "x".into(),
                index: index as u32,
                data,
            }),
        );
        r.receive("a", &chunk, &mut s, index as u64 * 29_999)
            .unwrap();
    }
    let end = frame(
        "a",
        Payload::SnapshotEnd(wire::SnapshotEnd {
            transfer_id: "x".into(),
        }),
    );
    r.receive("a", &end, &mut s, 299_990).unwrap();
    for _ in 0..1000 {
        let actions = r.tick(&mut s, 300_001);
        if let Some(ack) = ack(&actions) {
            assert!(ack.accepted);
            assert_eq!(s.log.operations.len(), 1);
            return;
        }
        thread::yield_now();
    }
    panic!("Snapshot finalization failed");
}
