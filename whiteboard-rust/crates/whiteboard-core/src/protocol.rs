use crate::{
    wire::{self, envelope::Payload},
    *,
};
use anyhow::{ensure, Context, Result};
use prost::Message;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
pub const RELIABLE_LIMIT: usize = 1024 * 1024;
pub const LIVE_LIMIT: usize = 64 * 1024;
pub const TRANSFER_LIMIT: usize = 16 * 1024 * 1024;
pub const CHUNK_LIMIT: usize = 4096;
pub fn sha256(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}
pub fn digest<'a>(operations: impl Iterator<Item = &'a Operation>) -> [u8; 32] {
    let mut xor = [0u8; 32];
    let mut count = 0u32;
    for op in operations {
        count += 1;
        for (a, b) in xor.iter_mut().zip(sha256(&op.canonical())) {
            *a ^= b
        }
    }
    let mut b = b"WBD4".to_vec();
    b.extend(count.to_be_bytes());
    b.extend(xor);
    sha256(&b)
}
pub fn snapshot<'a>(operations: impl Iterator<Item = &'a Operation>) -> Result<Vec<u8>> {
    let mut ops: Vec<_> = operations.collect();
    ops.sort_by(|a, b| a.stamp().cmp(b.stamp()));
    ensure!(ops.len() <= 10_000, "Too many snapshot operations");
    let mut b = b"WBS4".to_vec();
    b.extend((ops.len() as u32).to_be_bytes());
    for op in ops {
        let json = op.canonical();
        ensure!(
            b.len() + 4 + json.len() <= TRANSFER_LIMIT,
            "Snapshot byte limit"
        );
        b.extend((json.len() as u32).to_be_bytes());
        b.extend(json);
    }
    Ok(b)
}
pub fn decode_snapshot(mut b: &[u8]) -> Result<Vec<Operation>> {
    ensure!(
        (8..=TRANSFER_LIMIT).contains(&b.len()) && &b[..4] == b"WBS4",
        "Invalid snapshot header"
    );
    b = &b[4..];
    fn take_u32(b: &mut &[u8]) -> Result<usize> {
        ensure!(b.len() >= 4, "Truncated length");
        let n = u32::from_be_bytes(b[..4].try_into()?) as usize;
        *b = &b[4..];
        Ok(n)
    }
    let count = take_u32(&mut b)?;
    ensure!(count <= 10_000, "Too many operations");
    let mut ops = Vec::with_capacity(count);
    let mut ids = BTreeSet::new();
    let mut authors = BTreeSet::new();
    let mut erases = 0;
    for _ in 0..count {
        let n = take_u32(&mut b)?;
        ensure!(
            (1..=512 * 1024).contains(&n) && n <= b.len(),
            "Invalid operation length"
        );
        let op = Operation::decode(&b[..n])?;
        op.validate(None)?;
        b = &b[n..];
        ensure!(ids.insert(op.id().clone()), "Duplicate snapshot identity");
        authors.insert(op.id().sender_peer_key.clone());
        if matches!(op, Operation::Erase { .. }) {
            erases += 1;
        }
        ensure!(
            authors.len() <= 64 && erases <= 128,
            "Snapshot author/eraser limit"
        );
        ops.push(op);
    }
    ensure!(b.is_empty(), "Trailing snapshot bytes");
    Ok(ops)
}
pub fn envelope(peer: &str, sequence: u64, lamport: u64, payload: Payload) -> wire::Envelope {
    wire::Envelope {
        protocol_version: 5,
        board_id: "demo".into(),
        sender_peer_key: peer.into(),
        sender_sequence: sequence,
        lamport,
        payload: Some(payload),
    }
}
pub fn encode_operation(op: &Operation) -> Result<Vec<u8>> {
    op.validate(None)?;
    Ok(envelope(
        &op.id().sender_peer_key,
        op.id().sender_sequence,
        op.stamp().lamport,
        Payload::Operation(wire::ReliableOperation {
            operation_json: op.canonical(),
        }),
    )
    .encode_to_vec())
}
pub fn decode_envelope(b: &[u8], peer: &str) -> Result<wire::Envelope> {
    ensure!(b.len() <= RELIABLE_LIMIT, "Reliable frame too large");
    let e = wire::Envelope::decode(b)?;
    ensure!(
        e.protocol_version == 5,
        "Incompatible protocol version {}",
        e.protocol_version
    );
    ensure!(
        e.board_id == "demo" && valid_key(&e.sender_peer_key) && e.sender_peer_key == peer,
        "Board or connected sender mismatch"
    );
    ensure!(
        (1..=MAX_COUNTER).contains(&e.sender_sequence)
            && e.lamport <= MAX_COUNTER
            && e.payload.is_some(),
        "Invalid envelope counter/payload"
    );
    if let Some(Payload::Hello(h)) = &e.payload {
        ensure!(
            e.lamport <= MAX_LAMPORT && h.state_digest.len() == 32,
            "Invalid Hello clock/digest"
        );
        decode_profile(&h.profile_json, peer)?;
    }
    Ok(e)
}
pub fn decode_operation(e: &wire::Envelope, op: &wire::ReliableOperation) -> Result<Operation> {
    let op = Operation::decode(&op.operation_json)?;
    op.validate(Some(&e.sender_peer_key))?;
    ensure!(
        op.id().sender_sequence == e.sender_sequence && op.stamp().lamport == e.lamport,
        "Envelope operation clock mismatch"
    );
    Ok(op)
}
pub fn decode_profile(b: &[u8], peer: &str) -> Result<Profile> {
    ensure!(b.len() <= 4096, "Profile too large");
    let p: Profile = serde_json::from_slice(b)?;
    p.validate()?;
    ensure!(p.peer_key == peer, "Profile sender mismatch");
    Ok(p)
}
pub fn encode_live(p: &Preview) -> Result<Vec<u8>> {
    ensure!(
        p.tool != Tool::Hand
            && valid_key(&p.peer)
            && valid_gesture(&p.session)
            && valid_gesture(&p.gesture)
            && (1..=MAX_COUNTER).contains(&p.sequence)
            && PALETTE.contains(&p.color)
            && (1..=64).contains(&p.points.len())
            && p.points.iter().all(|p| p.valid()),
        "Invalid preview"
    );
    let mut prev = Point::default();
    let mut deltas = Vec::new();
    for point in &p.points {
        deltas.extend([point.x - prev.x, point.y - prev.y]);
        prev = *point;
    }
    Ok(wire::LiveEnvelope {
        protocol_version: 5,
        board_id: "demo".into(),
        sender_peer_key: p.peer.clone(),
        sender_sequence: p.sequence,
        sender_session_id: p.session.clone(),
        preview: Some(wire::LivePreview {
            tool: p.tool as u32,
            color_argb: p.color,
            coordinate_deltas: deltas,
            gesture_id: p.gesture.clone(),
        }),
    }
    .encode_to_vec())
}
pub fn decode_live(b: &[u8], peer: &str, now: u64) -> Result<Preview> {
    ensure!(b.len() <= LIVE_LIMIT, "Live frame too large");
    let e = wire::LiveEnvelope::decode(b)?;
    let p = e.preview.context("Missing preview")?;
    ensure!(
        e.protocol_version == 5
            && e.board_id == "demo"
            && valid_key(&e.sender_peer_key)
            && e.sender_peer_key == peer,
        "Live version/board/sender mismatch"
    );
    ensure!(
        (1..=MAX_COUNTER).contains(&e.sender_sequence)
            && valid_gesture(&e.sender_session_id)
            && valid_gesture(&p.gesture_id)
            && PALETTE.contains(&p.color_argb),
        "Invalid preview fields"
    );
    ensure!(
        (2..=128).contains(&p.coordinate_deltas.len()) && p.coordinate_deltas.len() % 2 == 0,
        "Invalid deltas"
    );
    let mut point = Point::default();
    let mut points = Vec::new();
    for d in p.coordinate_deltas.chunks_exact(2) {
        point.x = point.x.checked_add(d[0]).context("Coordinate overflow")?;
        point.y = point.y.checked_add(d[1]).context("Coordinate overflow")?;
        ensure!(point.valid(), "Live point out of bounds");
        points.push(point);
    }
    Ok(Preview {
        peer: peer.into(),
        session: e.sender_session_id,
        sequence: e.sender_sequence,
        gesture: p.gesture_id,
        tool: Tool::from_wire(p.tool)?,
        color: p.color_argb,
        points,
        expires: now.saturating_add(2000),
    })
}

pub fn valid_transfer(id: &str) -> bool {
    !id.trim().is_empty() && utf16_len(id) <= 128
}

/// Bounded chunk assembly. Validate declarations before allocating.
#[derive(Debug)]
pub struct Assembly {
    pub id: String,
    pub count: usize,
    pub bytes: usize,
    pub hash: Vec<u8>,
    pub started: u64,
    pub touched: u64,
    chunks: BTreeMap<u32, Vec<u8>>,
    received: usize,
}
impl Assembly {
    pub fn new(id: String, count: u32, bytes: u64, hash: Vec<u8>, now: u64) -> Result<Self> {
        ensure!(
            valid_transfer(&id)
                && (1..=CHUNK_LIMIT).contains(&(count as usize))
                && (1..=TRANSFER_LIMIT as u64).contains(&bytes)
                && (count as u64) <= bytes
                && hash.len() == 32,
            "Invalid transfer declaration"
        );
        Ok(Self {
            id,
            count: count as usize,
            bytes: bytes as usize,
            hash,
            started: now,
            touched: now,
            chunks: BTreeMap::new(),
            received: 0,
        })
    }
    pub fn expired(&self, now: u64) -> bool {
        now.saturating_sub(self.touched) > 30_000 || now.saturating_sub(self.started) > 300_000
    }
    pub fn push(&mut self, index: u32, data: Vec<u8>, now: u64) -> Result<()> {
        ensure!(
            !self.expired(now) && (index as usize) < self.count && !data.is_empty(),
            "Expired/invalid chunk"
        );
        if let Some(old) = self.chunks.get(&index) {
            ensure!(old == &data, "Conflicting duplicate chunk");
            return Ok(());
        }
        ensure!(
            self.received + data.len() <= self.bytes,
            "Chunk byte overflow"
        );
        self.received += data.len();
        self.touched = now;
        self.chunks.insert(index, data);
        Ok(())
    }
    pub fn complete(&self) -> bool {
        self.chunks.len() == self.count && self.received == self.bytes
    }
    pub fn finish(self) -> Result<Vec<u8>> {
        ensure!(self.complete(), "Incomplete transfer");
        let mut bytes = Vec::with_capacity(self.bytes);
        for b in self.chunks.into_values() {
            bytes.extend(b)
        }
        ensure!(
            sha256(&bytes).as_slice() == self.hash,
            "Transfer checksum mismatch"
        );
        Ok(bytes)
    }
    pub fn matches(&self, c: &wire::ReliableChunk) -> bool {
        self.id == c.transfer_id
            && self.count == c.chunk_count as usize
            && self.bytes as u64 == c.byte_count
            && self.hash == c.sha256
    }
}
/// Include encoded envelope overhead, and recheck against the actual stream on send.
pub fn reliable_frames(
    bytes: Vec<u8>,
    limit: usize,
    peer: &str,
    seq: u64,
    lamport: u64,
    id: &str,
) -> Result<Vec<Vec<u8>>> {
    let limit = limit.min(RELIABLE_LIMIT);
    if bytes.len() <= limit {
        return Ok(vec![bytes]);
    }
    ensure!(
        bytes.len() <= RELIABLE_LIMIT && limit > 1024,
        "Stream maximum too small"
    );
    let size = limit - 1024;
    let count = bytes.len().div_ceil(size);
    ensure!(count <= CHUNK_LIMIT, "Too many reliable chunks");
    let hash = sha256(&bytes).to_vec();
    bytes
        .chunks(size)
        .enumerate()
        .map(|(index, data)| {
            let frame = envelope(
                peer,
                seq,
                lamport,
                Payload::ReliableChunk(wire::ReliableChunk {
                    transfer_id: id.into(),
                    chunk_count: count as u32,
                    byte_count: bytes.len() as u64,
                    sha256: hash.clone(),
                    index: index as u32,
                    data: data.to_vec(),
                }),
            )
            .encode_to_vec();
            ensure!(
                frame.len() <= limit,
                "Chunk overhead exceeds stream maximum"
            );
            Ok(frame)
        })
        .collect()
}
