use super::*;
use crate::{protocol::*, wire::envelope::Payload};
use prost::Message;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name),
    )
    .unwrap()
}
fn operation(name: &str) -> Operation {
    Operation::decode(&fixture(name)).unwrap()
}
fn session(peer: &str) -> Session {
    Session::new(Clock::new(peer.into(), 0, 0, Box::new(MemoryReservations)).unwrap())
}
fn clear(peer: &str, n: u64, lamport: u64) -> Operation {
    Operation::Clear {
        id: OperationId {
            sender_peer_key: peer.into(),
            sender_sequence: n,
        },
        stamp: Stamp {
            lamport,
            peer_key: peer.into(),
            sender_sequence: n,
        },
    }
}
#[test]
fn swift_canonical_fixtures_cover_every_object_and_operation() {
    for name in [
        "commit-freehand",
        "commit-line",
        "commit-rectangle",
        "commit-ellipse",
        "commit-text",
        "erase",
        "clear",
        "profile",
    ] {
        let bytes = fixture(&format!("{name}.json"));
        let op = Operation::decode(&bytes).unwrap();
        op.validate(None).unwrap();
        assert_eq!(op.canonical(), bytes);
        let suffix = name.strip_prefix("commit-").unwrap_or(name);
        let e = decode_envelope(&fixture(&format!("operation-{suffix}.pb")), "pkA").unwrap();
        let Some(Payload::Operation(ref p)) = e.payload else {
            panic!()
        };
        assert_eq!(decode_operation(&e, p).unwrap(), op);
        let rust = wire::Envelope::decode(encode_operation(&op).unwrap().as_slice()).unwrap();
        assert_eq!(rust, e);
    }
    for kind in ["freehand", "line", "rectangle", "ellipse", "text"] {
        let bytes = fixture(&format!("object-{kind}.json"));
        let o: Object = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(serde_json::to_vec(&o).unwrap(), bytes);
    }
    let bytes = fixture("user-profile.json");
    let p = decode_profile(&bytes, "pkA").unwrap();
    assert_eq!(serde_json::to_vec(&p).unwrap(), bytes);
}
#[test]
fn swift_snapshots_and_digests_are_byte_equal() {
    let bytes = fixture("snapshot.bin");
    let ops = decode_snapshot(&bytes).unwrap();
    assert_eq!(snapshot(ops.iter()).unwrap(), bytes);
    assert_eq!(digest(ops.iter()).as_slice(), fixture("digest.bin"));
}
#[test]
fn swift_live_delta_fixture_is_semantically_equal() {
    let p = decode_live(&fixture("live.pb"), "pkA", 100).unwrap();
    assert_eq!(p.points, vec![Point::new(100, 200), Point::new(95, 230)]);
    assert_eq!(p.expires, 2100);
    assert_eq!(
        wire::LiveEnvelope::decode(encode_live(&p).unwrap().as_slice()).unwrap(),
        wire::LiveEnvelope::decode(fixture("live.pb").as_slice()).unwrap()
    );
}
#[test]
fn swift_control_fixtures_decode() {
    for name in [
        "hello",
        "snapshot-begin",
        "snapshot-chunk",
        "snapshot-end",
        "snapshot-ack",
        "reliable-chunk",
    ] {
        let bytes = fixture(&format!("{name}.pb"));
        let e = decode_envelope(&bytes, "pkA").unwrap();
        assert_eq!(decode_envelope(&e.encode_to_vec(), "pkA").unwrap(), e);
        match e.payload.unwrap() {
            Payload::Hello(h) => {
                assert_eq!(h.state_digest, fixture("digest.bin"));
                assert_eq!(h.profile_json, fixture("user-profile.json"));
            }
            Payload::SnapshotBegin(b) => {
                assert_eq!(b.byte_count as usize, fixture("snapshot.bin").len());
                assert_eq!(b.sha256, sha256(&fixture("snapshot.bin")));
            }
            Payload::SnapshotChunk(c) => assert_eq!(c.data, fixture("snapshot.bin")),
            Payload::SnapshotEnd(e) => assert_eq!(e.transfer_id, "transfer-A"),
            Payload::SnapshotAck(a) => assert!(a.busy && !a.accepted),
            Payload::ReliableChunk(c) => assert_eq!(c.data, fixture("operation-freehand.pb")),
            _ => panic!(),
        }
    }
}
#[test]
fn defaults_shuffled_keys_and_unknown_fields_canonicalize() {
    let op = operation("erase.json");
    let mut value: serde_json::Value = serde_json::from_slice(&op.canonical()).unwrap();
    let map = value.as_object_mut().unwrap();
    map.remove("radius");
    map.remove("gestureId");
    map.insert("future".into(), true.into());
    let decoded = Operation::decode(&serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(decoded, op);
    let mut value: serde_json::Value =
        serde_json::from_slice(&fixture("commit-text.json")).unwrap();
    value["gestureId"] = "".into();
    assert!(Operation::decode(&serde_json::to_vec(&value).unwrap())
        .unwrap()
        .validate(None)
        .is_err());
}
#[test]
fn kotlin_escaping_and_utf16_limits() {
    let s = "a\"b\\c/d\te\rf\u{c}g\u{8}h\u{1}";
    assert_eq!(
        serde_json::to_vec(s).unwrap(),
        fixture("escaped-string.json")
    );
    assert!(valid_text(&"🎨".repeat(12), 24));
    assert!(!valid_text(&"🎨".repeat(13), 24));
    assert!(!valid_text("Ada\u{85}", 24));
    assert!(utf16_cmp("\u{10000}", "\u{e000}").is_lt());
}
#[test]
fn same_id_conflicts_choose_utf16_winner_in_both_orders() {
    let a = operation("conflict-astral.json");
    let b = operation("conflict-bmp.json");
    let mut x = session("x");
    let mut y = session("y");
    x.apply(&[a.clone(), b.clone()]).unwrap();
    y.apply(&[b, a.clone()]).unwrap();
    assert_eq!(x.log.digest(), y.log.digest());
    assert_eq!(x.log.operations.values().next().unwrap(), &a);
}
#[test]
fn missing_middle_changes_digest_even_with_same_high_water() {
    let a = clear("a", 1, 1);
    let b = clear("a", 2, 2);
    let c = clear("a", 3, 3);
    assert_ne!(
        digest([&a, &c].into_iter()),
        digest([&a, &b, &c].into_iter())
    );
}
#[test]
fn reducer_permutations_duplicates_clear_and_erase_converge() {
    let ops = vec![
        operation("commit-freehand.json"),
        operation("commit-line.json"),
        operation("erase.json"),
        operation("clear.json"),
    ];
    let expected = Board::rebuild(ops.iter());
    fn permutations(p: Vec<Operation>, remaining: Vec<Operation>, expected: &Board) {
        if remaining.is_empty() {
            let mut s = session("local");
            for op in &p {
                s.apply(&[op.clone(), op.clone()]).unwrap();
            }
            assert_eq!(&s.board, expected);
            return;
        }
        for i in 0..remaining.len() {
            let mut next = p.clone();
            next.push(remaining[i].clone());
            let mut rest = remaining.clone();
            rest.remove(i);
            permutations(next, rest, expected);
        }
    }
    permutations(vec![], ops, &expected);
}
#[test]
fn eraser_capsule_boundaries_and_swift_lineage() {
    let id = OperationId {
        sender_peer_key: "a".into(),
        sender_sequence: 1,
    };
    let parent = ObjectId {
        origin: id.clone(),
        fragment_digest: String::new(),
    };
    let eraser = OperationId {
        sender_peer_key: "b".into(),
        sender_sequence: 1,
    };
    let o = Object::Freehand {
        id: parent.clone(),
        stamp: Stamp {
            lamport: 1,
            peer_key: "a".into(),
            sender_sequence: 1,
        },
        color_argb: PALETTE[0],
        width: 2,
        points: vec![Point::new(0, 50), Point::new(100, 50)],
    };
    let result = geometry::erase(&[o], &eraser, &[Point::new(50, 40), Point::new(50, 60)], 5);
    assert_eq!(result.len(), 2);
    let Object::Freehand { points, .. } = &result[0] else {
        panic!()
    };
    assert_eq!(points, &vec![Point::new(0, 50), Point::new(44, 50)]);
    assert_eq!(
        geometry::child_id(&parent, &eraser, 0)
            .fragment_digest
            .as_bytes(),
        fixture("fragment-id.txt")
    );
}
#[test]
fn render_cap_admission_remains_ordered_after_erase() {
    let mut ops = Vec::new();
    for i in 1..=514 {
        let id = OperationId {
            sender_peer_key: "a".into(),
            sender_sequence: i,
        };
        let stamp = Stamp {
            lamport: i,
            peer_key: "a".into(),
            sender_sequence: i,
        };
        ops.push(Operation::Commit {
            id: id.clone(),
            stamp: stamp.clone(),
            board_object: Object::Line {
                id: ObjectId {
                    origin: id,
                    fragment_digest: String::new(),
                },
                stamp,
                color_argb: PALETTE[0],
                width: 10,
                start: Point::new(0, i as i32),
                end: Point::new(10, i as i32),
            },
            gesture_id: format!("g{i}"),
        });
    }
    let board = Board::rebuild(ops.iter());
    assert_eq!(board.objects.len(), 512);
    assert_eq!(board.objects.last().unwrap().stamp().lamport, 512);
    ops.reverse();
    assert_eq!(Board::rebuild(ops.iter()), board);
}
#[test]
fn malicious_frames_sender_counters_coordinates_and_versions_rejected() {
    assert!(decode_envelope(&fixture("hello.pb"), "other").is_err());
    let mut e = wire::Envelope::decode(fixture("hello.pb").as_slice()).unwrap();
    e.protocol_version = 4;
    assert!(decode_envelope(&e.encode_to_vec(), "pkA").is_err());
    e.protocol_version = 5;
    e.sender_sequence = MAX_COUNTER + 1;
    assert!(decode_envelope(&e.encode_to_vec(), "pkA").is_err());
    let mut live = wire::LiveEnvelope::decode(fixture("live.pb").as_slice()).unwrap();
    live.preview.as_mut().unwrap().coordinate_deltas = vec![i32::MAX, 0, 1, 0];
    assert!(decode_live(&live.encode_to_vec(), "pkA", 0).is_err());
    assert!(decode_live(&vec![0; LIVE_LIMIT + 1], "pkA", 0).is_err());
    let mut e = wire::Envelope::decode(fixture("operation-line.pb").as_slice()).unwrap();
    e.lamport += 1;
    let Some(Payload::Operation(ref op)) = e.payload else {
        panic!()
    };
    assert!(decode_operation(&e, op).is_err());
    for n in 0..200 {
        let bytes: Vec<_> = (0..n).map(|i| ((i * 193 + n * 71) % 256) as u8).collect();
        let _ = decode_envelope(&bytes, "a");
        let _ = decode_live(&bytes, "a", 0);
        let _ = decode_snapshot(&bytes);
    }
}
#[test]
fn snapshot_rejects_duplicates_trailing_bytes_and_invalid_lengths() {
    let mut b = fixture("snapshot.bin");
    b.push(0);
    assert!(decode_snapshot(&b).is_err());
    let mut b = b"WBS4".to_vec();
    b.extend(10_001u32.to_be_bytes());
    assert!(decode_snapshot(&b).is_err());
    let op = operation("clear.json");
    let b = snapshot([&op, &op].into_iter()).unwrap();
    assert!(decode_snapshot(&b).is_err());
}
#[test]
fn chunks_bound_memory_check_duplicates_hashes_and_deadlines() {
    assert!(Assembly::new("x".into(), 4097, 100, vec![0; 32], 0).is_err());
    assert!(Assembly::new("x".into(), 1, TRANSFER_LIMIT as u64 + 1, vec![0; 32], 0).is_err());
    let mut a = Assembly::new("x".into(), 2, 4, sha256(b"abcd").to_vec(), 0).unwrap();
    a.push(1, b"cd".to_vec(), 1).unwrap();
    a.push(1, b"cd".to_vec(), 2).unwrap();
    assert!(a.push(1, b"xy".to_vec(), 3).is_err());
    a.push(0, b"ab".to_vec(), 4).unwrap();
    assert_eq!(a.finish().unwrap(), b"abcd");
    let mut a = Assembly::new("x".into(), 1, 2, vec![0; 32], 0).unwrap();
    a.push(0, b"ab".to_vec(), 0).unwrap();
    assert!(a.finish().is_err());
    let mut a = Assembly::new("x".into(), 1, 2, vec![0; 32], 0).unwrap();
    assert!(a.push(0, b"ab".to_vec(), 30_001).is_err());
}
#[test]
fn reliable_chunking_includes_envelope_overhead() {
    let b = vec![7; 40_000];
    let frames = reliable_frames(b.clone(), 2048, "a", 1, 0, "x").unwrap();
    let mut a = None;
    for frame in frames {
        assert!(frame.len() <= 2048);
        let e = decode_envelope(&frame, "a").unwrap();
        let Some(Payload::ReliableChunk(c)) = e.payload else {
            panic!()
        };
        let a = a.get_or_insert_with(|| {
            Assembly::new(c.transfer_id, c.chunk_count, c.byte_count, c.sha256, 0).unwrap()
        });
        a.push(c.index, c.data, 0).unwrap();
    }
    assert_eq!(a.unwrap().finish().unwrap(), b);
}
#[test]
fn admission_is_atomic_on_limits_and_persistence_failure() {
    struct Fail;
    impl Reservations for Fail {
        fn reserve(&mut self, _: u64, _: u64) -> anyhow::Result<()> {
            anyhow::bail!("disk full")
        }
    }
    let mut s = Session::new(Clock::new("local".into(), 0, 0, Box::new(Fail)).unwrap());
    assert!(s.apply(&[clear("a", 1, 1)]).is_err());
    assert!(s.log.operations.is_empty());
    let ops: Vec<_> = (0..65).map(|i| clear(&format!("p{i}"), 1, 1)).collect();
    assert!(OperationLog::default().merged(&ops).is_err());
}
#[test]
fn independent_clock_blocks_and_observed_remote_history() {
    struct Record(Arc<Mutex<Vec<(u64, u64)>>>);
    impl Reservations for Record {
        fn reserve(&mut self, s: u64, l: u64) -> anyhow::Result<()> {
            self.0.lock().unwrap().push((s, l));
            Ok(())
        }
    }
    let records = Arc::new(Mutex::new(Vec::new()));
    let mut c = Clock::new("local".into(), 0, 0, Box::new(Record(records.clone()))).unwrap();
    c.next_stamp().unwrap();
    c.observe(&[clear("remote", 1, 100_000)]).unwrap();
    assert_eq!(records.lock().unwrap()[1].0, 256);
    let (id, stamp) = c.next_stamp().unwrap();
    assert_eq!(id.sender_sequence, 2);
    assert_eq!(stamp.lamport, 100_001);
}
#[test]
fn previews_expire_discard_old_sessions_and_do_not_resurrect_commits() {
    let mut s = session("local");
    let p = decode_live(&fixture("live.pb"), "pkA", 0).unwrap();
    s.preview(p.clone());
    let mut old = p.clone();
    old.sequence -= 1;
    s.preview(old);
    assert_eq!(s.previews["pkA"].sequence, 9);
    let mut new = p.clone();
    new.session = "new".into();
    new.sequence = 1;
    s.preview(new);
    s.preview(p);
    assert_eq!(s.previews["pkA"].session, "new");
    s.expire(2000);
    assert!(s.previews.is_empty());
    let mut op = operation("commit-line.json");
    let Operation::Commit { gesture_id, .. } = &mut op else {
        panic!()
    };
    *gesture_id = "g-live".into();
    s.apply(&[op]).unwrap();
    let mut p = decode_live(&fixture("live.pb"), "pkA", 0).unwrap();
    p.session = "third".into();
    s.preview(p);
    assert!(s.previews.is_empty());
}

#[test]
fn kotlin_and_swift_exported_material_are_identical() {
    assert_eq!(fixture("kotlin-snapshot.bin"), fixture("snapshot.bin"));
    assert_eq!(fixture("kotlin-digest.bin"), fixture("digest.bin"));
}
