use crate::*;
use anyhow::{ensure, Result};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// A reservation must be durable before the session publishes or acknowledges history.
pub trait Reservations: Send {
    fn reserve(&mut self, sequence: u64, lamport: u64) -> Result<()>;
}
pub struct MemoryReservations;
impl Reservations for MemoryReservations {
    fn reserve(&mut self, _: u64, _: u64) -> Result<()> {
        Ok(())
    }
}
pub struct Clock {
    pub peer: String,
    pub sequence: u64,
    pub lamport: u64,
    sequence_limit: u64,
    lamport_limit: u64,
    storage: Box<dyn Reservations>,
}
impl Clock {
    pub fn new(
        peer: String,
        sequence: u64,
        lamport: u64,
        storage: Box<dyn Reservations>,
    ) -> Result<Self> {
        ensure!(
            sequence <= MAX_COUNTER && lamport <= MAX_LAMPORT,
            "Exhausted/corrupt clock metadata"
        );
        Ok(Self {
            peer,
            sequence,
            lamport,
            sequence_limit: sequence,
            lamport_limit: lamport,
            storage,
        })
    }
    fn reserve(&mut self, seq: u64, lam: u64) -> Result<()> {
        ensure!(
            seq <= MAX_COUNTER && lam <= MAX_LAMPORT,
            "Operation clock exhausted"
        );
        if seq > self.sequence_limit || lam > self.lamport_limit {
            let s = if seq > self.sequence_limit {
                seq.saturating_add(255).min(MAX_COUNTER)
            } else {
                self.sequence_limit
            };
            let l = if lam > self.lamport_limit {
                lam.saturating_add(255).min(MAX_LAMPORT)
            } else {
                self.lamport_limit
            };
            self.storage.reserve(s, l)?;
            self.sequence_limit = s;
            self.lamport_limit = l;
        }
        Ok(())
    }
    pub fn next_stamp(&mut self) -> Result<(OperationId, Stamp)> {
        let s = self.sequence + 1;
        let l = self.lamport + 1;
        self.reserve(s, l)?;
        self.sequence = s;
        self.lamport = l;
        Ok((
            OperationId {
                sender_peer_key: self.peer.clone(),
                sender_sequence: s,
            },
            Stamp {
                lamport: l,
                peer_key: self.peer.clone(),
                sender_sequence: s,
            },
        ))
    }
    pub fn observe_lamport(&mut self, remote: u64) -> Result<()> {
        let next = remote.max(self.lamport);
        self.reserve(self.sequence, next)?;
        self.lamport = next;
        Ok(())
    }
    pub fn observe(&mut self, ops: &[Operation]) -> Result<()> {
        let l = ops
            .iter()
            .map(|o| o.stamp().lamport)
            .max()
            .unwrap_or(0)
            .max(self.lamport);
        let seq = ops
            .iter()
            .filter(|o| o.id().sender_peer_key == self.peer)
            .map(|o| o.id().sender_sequence)
            .max()
            .unwrap_or(0)
            .max(self.sequence);
        self.reserve(seq, l)?;
        self.lamport = l;
        self.sequence = seq;
        Ok(())
    }
}
#[derive(Clone, Debug, Default)]
pub struct OperationLog {
    pub operations: BTreeMap<OperationId, Operation>,
}
impl OperationLog {
    pub fn merged(&self, incoming: &[Operation]) -> Result<Self> {
        let mut next = self.clone();
        for op in incoming {
            op.validate(None)?;
            let id = op.id().clone();
            if let Some(prior) = next.operations.get(&id) {
                if utf16_cmp(
                    std::str::from_utf8(&prior.canonical())?,
                    std::str::from_utf8(&op.canonical())?,
                )
                .is_le()
                {
                    continue;
                }
            }
            next.operations.insert(id, op.clone());
        }
        ensure!(
            next.operations.len() <= 10_000,
            "Session operation limit reached"
        );
        ensure!(
            next.operations
                .values()
                .filter(|o| matches!(o, Operation::Erase { .. }))
                .count()
                <= 128,
            "Session erase limit reached"
        );
        ensure!(
            next.operations
                .keys()
                .map(|id| &id.sender_peer_key)
                .collect::<BTreeSet<_>>()
                .len()
                <= 64,
            "Session author limit reached"
        );
        ensure!(
            8 + next
                .operations
                .values()
                .map(|o| 4 + o.canonical().len())
                .sum::<usize>()
                <= protocol::TRANSFER_LIMIT,
            "Session snapshot byte limit reached"
        );
        Ok(next)
    }
    pub fn digest(&self) -> [u8; 32] {
        protocol::digest(self.operations.values())
    }
}
pub struct Session {
    pub clock: Clock,
    pub log: OperationLog,
    pub board: Board,
    pub previews: BTreeMap<String, Preview>,
    pub profiles: BTreeMap<String, Profile>,
    live_sessions: BTreeMap<String, (String, u64, VecDeque<String>)>,
    committed: VecDeque<(String, String)>,
}
impl Session {
    pub fn new(clock: Clock) -> Self {
        Self {
            clock,
            log: OperationLog::default(),
            board: Board::default(),
            previews: BTreeMap::new(),
            profiles: BTreeMap::new(),
            live_sessions: BTreeMap::new(),
            committed: VecDeque::new(),
        }
    }
    /// All-or-nothing admission; persistence precedes publication and snapshot Ack.
    pub fn apply(&mut self, incoming: &[Operation]) -> Result<()> {
        let next = self.log.merged(incoming)?;
        self.clock.observe(incoming)?;
        for op in incoming {
            if let Some(g) = op.gesture() {
                let peer = &op.id().sender_peer_key;
                if self.previews.get(peer).is_some_and(|p| p.gesture == g) {
                    self.previews.remove(peer);
                }
                self.committed.push_back((peer.clone(), g.into()));
            }
        }
        while self.committed.len() > 1024 {
            self.committed.pop_front();
        }
        self.log = next;
        self.board = Board::rebuild(self.log.operations.values());
        self.profiles.extend(self.board.profiles.clone());
        Ok(())
    }
    pub fn local(
        &mut self,
        make: impl FnOnce(OperationId, Stamp) -> Operation,
    ) -> Result<Operation> {
        let (id, stamp) = self.clock.next_stamp()?;
        let op = make(id, stamp);
        self.apply(std::slice::from_ref(&op))?;
        Ok(op)
    }
    pub fn preview(&mut self, p: Preview) {
        if self
            .committed
            .contains(&(p.peer.clone(), p.gesture.clone()))
        {
            return;
        }
        if let Some((session, seq, retired)) = self.live_sessions.get_mut(&p.peer) {
            if *session == p.session {
                if p.sequence <= *seq {
                    return;
                }
                *seq = p.sequence;
            } else {
                if retired.contains(&p.session) {
                    return;
                }
                retired.push_back(session.clone());
                while retired.len() > 16 {
                    retired.pop_front();
                }
                *session = p.session.clone();
                *seq = p.sequence;
            }
        } else {
            if self.live_sessions.len() >= 10 {
                return;
            }
            self.live_sessions.insert(
                p.peer.clone(),
                (p.session.clone(), p.sequence, VecDeque::new()),
            );
        }
        self.previews.insert(p.peer.clone(), p);
    }
    pub fn expire(&mut self, now: u64) {
        self.previews.retain(|_, p| p.expires > now);
    }
    pub fn forget_peer(&mut self, peer: &str) {
        self.previews.remove(peer);
        self.live_sessions.remove(peer);
    }
}
