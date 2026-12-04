//! SDK-independent reliable protocol engine. Call only from the session owner.
use anyhow::{ensure, Context, Result};
use prost::Message;
use std::{
    collections::BTreeMap,
    sync::{mpsc, Arc},
};
use whiteboard_core::{
    protocol::{self, Assembly},
    wire::{self, envelope::Payload},
    *,
};

#[derive(Debug)]
pub enum Action {
    Send { peer: String, bytes: Vec<u8> },
    Reconnect { peer: String, reason: String },
}
struct Outgoing {
    id: String,
    bytes: Arc<Vec<u8>>,
    next: usize,
    retry_at: u64,
    waiting_since: Option<u64>,
    started: u64,
    failures: u32,
}
#[derive(Default)]
struct Peer {
    last_hello: u64,
    chunks: BTreeMap<String, Assembly>,
    outgoing: Option<Outgoing>,
    pub ready: bool,
}
struct Hydration {
    peer: String,
    id: String,
    assembly: Option<Assembly>,
    buffer: Vec<Operation>,
    buffer_bytes: usize,
    finalizing: Option<(u64, mpsc::Receiver<Result<Vec<Operation>>>)>,
}
pub struct Recovery {
    peers: BTreeMap<String, Peer>,
    hydration: Option<Hydration>,
    pub profile: Profile,
}
impl Recovery {
    pub fn new(profile: Profile) -> Self {
        Self {
            peers: BTreeMap::new(),
            hydration: None,
            profile,
        }
    }
    pub fn connected(&mut self, peer: &str, session: &Session, now: u64) -> Vec<Action> {
        self.peers.insert(peer.into(), Peer::default());
        self.hello(peer, session, now)
    }
    pub fn disconnected(&mut self, peer: &str) {
        self.peers.remove(peer);
        if self.hydration.as_ref().is_some_and(|h| h.peer == peer) {
            self.hydration = None;
        }
    }
    pub fn pause(&mut self) {
        self.peers.clear();
        self.hydration = None;
    }
    pub fn hydrating(&self, peer: &str) -> bool {
        self.hydration.as_ref().is_some_and(|h| h.peer == peer)
    }
    pub fn people(&self) -> Vec<(String, bool)> {
        self.peers
            .iter()
            .map(|(k, p)| (k.clone(), p.ready))
            .collect()
    }
    fn frame(&self, session: &Session, payload: Payload) -> Vec<u8> {
        protocol::envelope(
            &session.clock.peer,
            session.clock.sequence.max(1),
            session.clock.lamport,
            payload,
        )
        .encode_to_vec()
    }
    fn send(&self, peer: &str, session: &Session, payload: Payload) -> Action {
        Action::Send {
            peer: peer.into(),
            bytes: self.frame(session, payload),
        }
    }
    fn ack(
        &self,
        peer: &str,
        id: &str,
        accepted: bool,
        busy: bool,
        error: &str,
        s: &Session,
    ) -> Action {
        self.send(
            peer,
            s,
            Payload::SnapshotAck(wire::SnapshotAck {
                transfer_id: id.into(),
                accepted,
                busy,
                error: error.chars().take(160).collect(),
            }),
        )
    }
    fn hello(&mut self, peer: &str, s: &Session, now: u64) -> Vec<Action> {
        if let Some(p) = self.peers.get_mut(peer) {
            p.last_hello = now;
        }
        vec![self.send(
            peer,
            s,
            Payload::Hello(wire::Hello {
                profile_json: serde_json::to_vec(&self.profile).unwrap(),
                state_digest: s.log.digest().to_vec(),
            }),
        )]
    }
    pub fn advertise(&mut self, s: &Session, now: u64) -> Vec<Action> {
        let peers: Vec<_> = self.peers.keys().cloned().collect();
        peers
            .into_iter()
            .flat_map(|p| self.hello(&p, s, now))
            .collect()
    }
    fn offer(&mut self, peer: &str, s: &Session, now: u64) -> Result<()> {
        if s.log.operations.is_empty() {
            return Ok(());
        }
        let p = self.peers.get_mut(peer).context("Unknown state peer")?;
        if p.outgoing.is_none() {
            p.outgoing = Some(Outgoing {
                id: uuid::Uuid::new_v4().to_string(),
                bytes: Arc::new(protocol::snapshot(s.log.operations.values())?),
                next: 0,
                retry_at: now,
                waiting_since: None,
                started: now,
                failures: 0,
            });
        }
        Ok(())
    }
    pub fn receive(
        &mut self,
        peer: &str,
        bytes: &[u8],
        s: &mut Session,
        now: u64,
    ) -> Result<Vec<Action>> {
        ensure!(
            self.peers.contains_key(peer),
            "Reliable ingress from unadmitted peer"
        );
        let mut e = protocol::decode_envelope(bytes, peer)?;
        if let Some(Payload::ReliableChunk(c)) = &e.payload {
            let p = self.peers.get_mut(peer).unwrap();
            ensure!(
                c.byte_count <= protocol::RELIABLE_LIMIT as u64,
                "Reliable assembly exceeds frame limit"
            );
            if !p.chunks.contains_key(&c.transfer_id) {
                ensure!(p.chunks.len() < 4, "Too many incomplete reliable transfers");
                p.chunks.insert(
                    c.transfer_id.clone(),
                    Assembly::new(
                        c.transfer_id.clone(),
                        c.chunk_count,
                        c.byte_count,
                        c.sha256.clone(),
                        now,
                    )?,
                );
            }
            let assembly = p.chunks.get_mut(&c.transfer_id).unwrap();
            ensure!(assembly.matches(c), "Conflicting reliable transfer");
            ensure!(
                now.saturating_sub(assembly.started) <= 60_000
                    && now.saturating_sub(assembly.touched) <= 10_000,
                "Reliable assembly expired"
            );
            assembly.push(c.index, c.data.clone(), now)?;
            if !assembly.complete() {
                return Ok(vec![]);
            }
            let bytes = p.chunks.remove(&c.transfer_id).unwrap().finish()?;
            e = protocol::decode_envelope(&bytes, peer)?;
            ensure!(
                !matches!(e.payload, Some(Payload::ReliableChunk(_))),
                "Nested reliable chunks"
            );
        }
        let mut actions = Vec::new();
        match e.payload.as_ref().context("Missing payload")? {
            Payload::Hello(h) => {
                let profile = protocol::decode_profile(&h.profile_json, peer)?;
                s.profiles.insert(peer.into(), profile);
                // Reserve past advertised history before sending a local response.
                ensure!(e.lamport <= MAX_LAMPORT, "Remote clock exhausted");
                s.clock.observe_lamport(e.lamport)?;
                let equal = h.state_digest == s.log.digest();
                self.peers.get_mut(peer).unwrap().ready = equal;
                if !equal {
                    self.offer(peer, s, now)?;
                }
            }
            Payload::Operation(op) => {
                let op = protocol::decode_operation(&e, op)?;
                if let Some(h) = self.hydration.as_mut().filter(|h| h.peer == peer) {
                    let bytes = op.canonical().len();
                    ensure!(
                        h.buffer.len() < 64 && h.buffer_bytes + bytes <= 2 * 1024 * 1024,
                        "Hydration operation buffer full; reconnect to repair"
                    );
                    h.buffer_bytes += bytes;
                    h.buffer.push(op);
                } else {
                    s.apply(&[op])?;
                    actions.extend(self.advertise(s, now));
                }
            }
            Payload::SnapshotBegin(b) => {
                let assembly = Assembly::new(
                    b.transfer_id.clone(),
                    b.chunk_count,
                    b.byte_count,
                    b.sha256.clone(),
                    now,
                )?;
                if self.hydration.is_some() {
                    actions.push(self.ack(
                        peer,
                        &b.transfer_id,
                        false,
                        true,
                        "Hydration slot busy",
                        s,
                    ));
                } else {
                    self.hydration = Some(Hydration {
                        peer: peer.into(),
                        id: b.transfer_id.clone(),
                        assembly: Some(assembly),
                        buffer: Vec::new(),
                        buffer_bytes: 0,
                        finalizing: None,
                    });
                    s.previews.remove(peer);
                }
            }
            Payload::SnapshotChunk(c) => {
                ensure!(
                    protocol::valid_transfer(&c.transfer_id),
                    "Invalid snapshot chunk transfer id"
                );
                // Busy refusals may have crossed already queued chunks. Ignore only nonholders.
                if let Some(h) = self
                    .hydration
                    .as_mut()
                    .filter(|h| h.peer == peer && h.id == c.transfer_id)
                {
                    h.assembly
                        .as_mut()
                        .context("Chunk after SnapshotEnd")?
                        .push(c.index, c.data.clone(), now)?;
                }
            }
            Payload::SnapshotEnd(end) => {
                ensure!(
                    protocol::valid_transfer(&end.transfer_id),
                    "Invalid snapshot end transfer id"
                );
                if let Some(h) = self
                    .hydration
                    .as_mut()
                    .filter(|h| h.peer == peer && h.id == end.transfer_id)
                {
                    let a = h.assembly.take().context("Duplicate SnapshotEnd")?;
                    let (tx, rx) = mpsc::sync_channel(1);
                    std::thread::Builder::new()
                        .name("snapshot-decode".into())
                        .spawn(move || {
                            let result = a.finish().and_then(|b| protocol::decode_snapshot(&b));
                            let _ = tx.send(result);
                        })?;
                    h.finalizing = Some((now, rx));
                }
            }
            Payload::SnapshotAck(ack) => {
                ensure!(
                    protocol::valid_transfer(&ack.transfer_id)
                        && utf16_len(&ack.error) <= 256
                        && !(ack.busy && ack.accepted),
                    "Invalid snapshot Ack"
                );
                let p = self.peers.get_mut(peer).unwrap();
                if let Some(out) = p.outgoing.as_mut().filter(|o| o.id == ack.transfer_id) {
                    if ack.accepted {
                        p.outgoing = None;
                        actions.extend(self.hello(peer, s, now));
                    } else if ack.busy {
                        out.next = 0;
                        out.waiting_since = None;
                        out.retry_at = now + 1000;
                    } else {
                        out.failures += 1;
                        ensure!(out.failures <= 3, "Snapshot repeatedly refused");
                        out.next = 0;
                        out.waiting_since = None;
                        out.retry_at = now + (1000 << out.failures);
                    }
                }
            }
            Payload::ReliableChunk(_) => unreachable!(),
        }
        Ok(actions)
    }
    pub fn tick(&mut self, s: &mut Session, now: u64) -> Vec<Action> {
        let mut actions = Vec::new();
        let expired = self.hydration.as_ref().is_some_and(|h| {
            h.assembly.as_ref().is_some_and(|a| a.expired(now))
                || h.finalizing
                    .as_ref()
                    .is_some_and(|(t, _)| now.saturating_sub(*t) > 90_000)
        });
        if expired {
            if let Some(h) = self.hydration.take() {
                actions.push(self.ack(
                    &h.peer,
                    &h.id,
                    false,
                    false,
                    "Snapshot deadline exceeded",
                    s,
                ));
                actions.push(Action::Reconnect {
                    peer: h.peer,
                    reason: "Snapshot deadline exceeded".into(),
                });
            }
        }
        let finalized = self
            .hydration
            .as_ref()
            .and_then(|h| h.finalizing.as_ref())
            .and_then(|(_, rx)| match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(anyhow::anyhow!("Snapshot worker stopped")))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = finalized {
            let h = self.hydration.take().unwrap();
            match result.and_then(|mut ops| {
                let received = protocol::digest(ops.iter());
                ops.extend(h.buffer);
                s.apply(&ops)?;
                Ok(received)
            }) {
                Ok(received) => {
                    actions.push(self.ack(&h.peer, &h.id, true, false, "", s));
                    if received != s.log.digest() {
                        if let Err(e) = self.offer(&h.peer, s, now) {
                            actions.push(Action::Reconnect {
                                peer: h.peer.clone(),
                                reason: e.to_string(),
                            });
                        }
                    }
                    actions.extend(self.advertise(s, now));
                }
                Err(e) => {
                    actions.push(self.ack(&h.peer, &h.id, false, false, &e.to_string(), s));
                    actions.push(Action::Reconnect {
                        peer: h.peer,
                        reason: "Snapshot application failed".into(),
                    });
                }
            }
        }
        let peers: Vec<_> = self.peers.keys().cloned().collect();
        for peer in peers {
            let p = self.peers.get_mut(&peer).unwrap();
            if p.chunks.values().any(|c| {
                now.saturating_sub(c.touched) > 10_000 || now.saturating_sub(c.started) > 60_000
            }) {
                p.chunks.clear();
                actions.push(Action::Reconnect {
                    peer: peer.clone(),
                    reason: "Reliable assembly expired".into(),
                });
            }
            if let Some(out) = p.outgoing.as_mut() {
                if now.saturating_sub(out.started) > 420_000 {
                    p.outgoing = None;
                    actions.push(Action::Reconnect {
                        peer: peer.clone(),
                        reason: "Snapshot offer lifetime exceeded".into(),
                    });
                } else if out
                    .waiting_since
                    .is_some_and(|t| now.saturating_sub(t) > 90_000)
                {
                    out.failures += 1;
                    if out.failures > 3 {
                        p.outgoing = None;
                        actions.push(Action::Reconnect {
                            peer: peer.clone(),
                            reason: "Snapshot Ack deadline".into(),
                        });
                    } else {
                        out.next = 0;
                        out.waiting_since = None;
                        out.retry_at = now + 1000;
                    }
                } else if out.waiting_since.is_none() && now >= out.retry_at {
                    const SIZE: usize = 48 * 1024;
                    let count = out.bytes.len().div_ceil(SIZE);
                    let payload = if out.next == 0 {
                        Payload::SnapshotBegin(wire::SnapshotBegin {
                            transfer_id: out.id.clone(),
                            chunk_count: count as u32,
                            byte_count: out.bytes.len() as u64,
                            sha256: protocol::sha256(&out.bytes).to_vec(),
                        })
                    } else if out.next <= count {
                        let start = (out.next - 1) * SIZE;
                        Payload::SnapshotChunk(wire::SnapshotChunk {
                            transfer_id: out.id.clone(),
                            index: (out.next - 1) as u32,
                            data: out.bytes[start..(start + SIZE).min(out.bytes.len())].to_vec(),
                        })
                    } else {
                        out.waiting_since = Some(now);
                        Payload::SnapshotEnd(wire::SnapshotEnd {
                            transfer_id: out.id.clone(),
                        })
                    };
                    out.next += 1;
                    actions.push(self.send(&peer, s, payload));
                }
            }
            if self
                .peers
                .get(&peer)
                .is_some_and(|p| now.saturating_sub(p.last_hello) >= 1000)
            {
                actions.extend(self.hello(&peer, s, now));
            }
        }
        actions
    }
}
