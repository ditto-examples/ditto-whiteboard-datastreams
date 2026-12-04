//! Provisional 5.4 mappings, based on inspected Rust 5.3.0-dev declarations.
//! See SDK_CONTRACT.md. This is a real Data Streams adapter, never a fake fallback.
use crate::{
    admission::{admitted, initiates, retry_delay},
    config::Credentials,
    runtime::{DropOldest, Event, Lane, Transport},
};
use anyhow::{ensure, Context, Result};
use dittolive_ditto::{
    prelude::*,
    preview::{
        datastreams::{
            Acceptor, Inbound, NoArguments, Payload, Reliability, SendStatus, Stream,
            StreamCandidate,
        },
        peer_pubkey::PeerPubkey,
    },
};
use dittolive_ditto_base::Blocking;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
    str::FromStr,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore},
    task::JoinSet,
    time::Instant,
};
use whiteboard_core::{model::utf16_cmp, protocol};

const LIVE: &str = "wb_live";
const STATE: &str = "wb_state";
type Key = (String, &'static str);
struct Packet {
    bytes: Vec<u8>,
    _permit: OwnedSemaphorePermit,
}
struct ReliableQueue {
    tx: mpsc::Sender<Packet>,
    budget: Arc<Semaphore>,
}
impl ReliableQueue {
    fn push(&self, bytes: Vec<u8>) -> Result<()> {
        let permit = self
            .budget
            .clone()
            .try_acquire_many_owned(bytes.len() as u32)
            .context("Reliable peer queue saturated; reconnecting for repair")?;
        self.tx
            .try_send(Packet {
                bytes,
                _permit: permit,
            })
            .map_err(|_| anyhow::anyhow!("Reliable peer queue full or closed"))
    }
}
struct Inbox {
    state: Mutex<(VecDeque<Vec<u8>>, usize)>,
    live: DropOldest<Vec<u8>>,
    broken: AtomicBool,
}
impl Inbox {
    fn new() -> Self {
        Self {
            state: Mutex::new((VecDeque::new(), 0)),
            live: DropOldest::new(2),
            broken: AtomicBool::new(false),
        }
    }
    fn receive(&self, topic: &str, inbound: Inbound) {
        // Copy owned bytes only after checking peer-controlled lengths, then return promptly.
        let max = if topic == LIVE {
            protocol::LIVE_LIMIT
        } else {
            protocol::RELIABLE_LIMIT
        };
        if inbound.len() > max {
            self.broken.store(true, Ordering::Release);
            return;
        }
        let b = inbound.to_vec();
        if topic == LIVE {
            self.live.push(b);
        } else {
            let mut q = self.state.lock().unwrap();
            if q.0.len() >= 64 || q.1 + b.len() > 2 * 1024 * 1024 {
                self.broken.store(true, Ordering::Release);
            } else {
                q.1 += b.len();
                q.0.push_back(b);
            }
        }
    }
    fn pop(&self, peer: &str) -> Option<Event> {
        let mut q = self.state.lock().unwrap();
        if let Some(b) = q.0.pop_front() {
            q.1 -= b.len();
            return Some(Event::Reliable(peer.into(), b));
        }
        drop(q);
        self.live.pop().map(|b| Event::Live(peer.into(), b))
    }
}
#[derive(Clone, Copy)]
struct Control {
    active: bool,
    generation: u64,
    stop: bool,
}
#[derive(Default)]
struct Shared {
    admitted: RwLock<BTreeSet<String>>,
    inboxes: Mutex<BTreeMap<String, Arc<Inbox>>>,
    reliable: Mutex<BTreeMap<String, ReliableQueue>>,
    live: Mutex<BTreeMap<String, Arc<DropOldest<Vec<u8>>>>>,
    generation: AtomicU64,
}
impl Shared {
    fn clear(&self) {
        self.admitted.write().unwrap().clear();
        self.inboxes.lock().unwrap().clear();
        self.reliable.lock().unwrap().clear();
        self.live.lock().unwrap().clear();
    }
    fn same_inbox(&self, peer: &str, inbox: &Arc<Inbox>) -> bool {
        self.inboxes
            .lock()
            .unwrap()
            .get(peer)
            .is_some_and(|i| Arc::ptr_eq(i, inbox))
    }
    fn current(&self, generation: u64, peer: &str) -> bool {
        self.generation.load(Ordering::Acquire) == generation
            && self.admitted.read().unwrap().contains(peer)
    }
}
pub struct Driver {
    peer: String,
    runtime: Option<tokio::runtime::Runtime>,
    control: watch::Sender<Control>,
    shared: Arc<Shared>,
    events: mpsc::Receiver<(u64, Event)>,
    reconnect: mpsc::Sender<String>,
    round_robin: usize,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl Driver {
    pub fn new(credentials: Credentials, path: PathBuf) -> Result<Self> {
        let runtime = tokio::runtime::Runtime::new()?;
        let ditto=runtime.block_on(async {
            let mut config=DittoConfig::new(credentials.database,DittoConfigConnect::SmallPeersOnly{private_key:None}).with_persistence_directory(path);
            config.system_parameters.insert("network_enable_ngn".into(),true.into());
            config.system_parameters.insert("replication_over_ngn".into(),true.into());
            let ditto=Ditto::open_sync(config).map_err(|_|anyhow::anyhow!("Ditto initialization failed; check SDK/native artifacts and instance directory"))?;
            ditto.set_offline_only_license_token(&credentials.license).map_err(|_|anyhow::anyhow!("Ditto rejected DITTO_LICENSE; check the dedicated Whiteboard license and database"))?;
            ditto.update_transport_config(|c|{c.peer_to_peer.lan.enabled=true;c.peer_to_peer.bluetooth_le.enabled=false;c.peer_to_peer.awdl.enabled=false;c.peer_to_peer.wifi_aware.enabled=false;});
            Ok::<_,anyhow::Error>(ditto)
        })?;
        let peer = ditto.presence().graph().local_peer.peer_key.clone();
        ensure!(
            whiteboard_core::valid_key(&peer),
            "SDK returned invalid peer key"
        );
        let shared = Arc::new(Shared::default());
        let (control, rx) = watch::channel(Control {
            active: false,
            generation: 0,
            stop: false,
        });
        let (tx, events) = mpsc::channel(128);
        let (reconnect, reconnections) = mpsc::channel(32);
        let task = runtime.spawn(supervise(
            ditto,
            peer.clone(),
            shared.clone(),
            rx,
            tx,
            reconnections,
        ));
        Ok(Self {
            peer,
            runtime: Some(runtime),
            control,
            shared,
            events,
            reconnect,
            round_robin: 0,
            task: Some(task),
        })
    }
}
impl Transport for Driver {
    fn peer_key(&self) -> &str {
        &self.peer
    }
    fn set_active(&mut self, active: bool) -> Result<()> {
        let generation = self.shared.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared.clear();
        self.control
            .send(Control {
                active,
                generation,
                stop: false,
            })
            .context("SDK worker stopped")
    }
    fn send(&mut self, peer: &str, lane: Lane, bytes: Vec<u8>) -> Result<()> {
        match lane {
            Lane::Reliable => self
                .shared
                .reliable
                .lock()
                .unwrap()
                .get(peer)
                .context("State stream not ready")?
                .push(bytes),
            Lane::Live => {
                if let Some(q) = self.shared.live.lock().unwrap().get(peer) {
                    q.push(bytes);
                }
                Ok(())
            }
        }
    }
    fn poll(&mut self) -> Option<Event> {
        while let Ok((generation, event)) = self.events.try_recv() {
            if self.shared.generation.load(Ordering::Acquire) == generation {
                return Some(event);
            }
        }
        let inboxes: Vec<_> = self
            .shared
            .inboxes
            .lock()
            .unwrap()
            .iter()
            .map(|(p, i)| (p.clone(), i.clone()))
            .collect();
        for _ in 0..inboxes.len() {
            self.round_robin = (self.round_robin + 1) % inboxes.len();
            let (p, i) = &inboxes[self.round_robin];
            if let Some(e) = i.pop(p) {
                return Some(e);
            }
        }
        None
    }
    fn reconnect(&mut self, peer: &str) {
        if let Some(i) = self.shared.inboxes.lock().unwrap().get(peer) {
            i.broken.store(true, Ordering::Release);
        }
        let _ = self.reconnect.try_send(peer.into());
    }
    fn shutdown(&mut self) {
        let generation = self.shared.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared.clear();
        let _ = self.control.send(Control {
            active: false,
            generation,
            stop: true,
        });
        if let Some(rt) = self.runtime.take() {
            if let Some(mut task) = self.task.take() {
                if rt
                    .block_on(async {
                        tokio::time::timeout(Duration::from_secs(2), &mut task).await
                    })
                    .is_err()
                {
                    task.abort();
                }
            }
            rt.shutdown_timeout(Duration::from_secs(2));
        }
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn supervise(
    ditto: Ditto,
    local: String,
    shared: Arc<Shared>,
    mut control: watch::Receiver<Control>,
    events: mpsc::Sender<(u64, Event)>,
    mut reconnect: mpsc::Receiver<String>,
) {
    loop {
        let c = *control.borrow_and_update();
        if c.stop {
            break;
        }
        if !c.active {
            if control.changed().await.is_err() {
                break;
            }
            continue;
        }
        if ditto.sync().start().is_err() {
            let _ = events.try_send((
                c.generation,
                Event::Diagnostic(
                    "Ditto sync failed to start; check license and LAN access".into(),
                ),
            ));
            if control.changed().await.is_err() {
                break;
            }
            continue;
        }
        if active(
            &ditto,
            &local,
            &shared,
            c.generation,
            &mut control,
            &events,
            &mut reconnect,
        )
        .await
        .is_err()
        {
            let _ = events.try_send((
                c.generation,
                Event::Diagnostic("SDK stream binding failed; pause/resume to retry".into()),
            ));
            if control.changed().await.is_err() {
                break;
            }
        }
        shared.clear();
        ditto.sync().stop();
    }
    shared.clear();
    ditto.sync().stop();
    ditto.close();
}
fn reliability(topic: &str) -> Reliability {
    if topic == LIVE {
        Reliability::Unreliable
    } else {
        Reliability::Reliable
    }
}
fn receive_callback(
    shared: Arc<Shared>,
    inbox: Arc<Inbox>,
    peer: String,
    topic: &'static str,
    generation: u64,
) -> impl FnMut(Inbound, Blocking) + Send + Sync + 'static {
    move |inbound, _| {
        if shared.current(generation, &peer) && shared.same_inbox(&peer, &inbox) {
            inbox.receive(topic, inbound);
        }
    }
}
struct Retry {
    attempt: u32,
    at: Instant,
}
async fn active(
    ditto: &Ditto,
    local: &str,
    shared: &Arc<Shared>,
    generation: u64,
    control: &mut watch::Receiver<Control>,
    events: &mpsc::Sender<(u64, Event)>,
    reconnect: &mut mpsc::Receiver<String>,
) -> Result<()> {
    let endpoint = ditto.datastreams();
    let (installed_tx, mut installed) = mpsc::channel::<(Key, Arc<Inbox>, Stream<()>)>(32);
    let mut acceptors: Vec<Acceptor<()>> = Vec::new();
    for topic in [STATE, LIVE] {
        let sh = shared.clone();
        let tx = installed_tx.clone();
        let local = local.to_owned();
        let acceptor = endpoint
            .bind_topic(topic)
            .reliability(reliability(topic))
            .finish_with(
                move |candidate: StreamCandidate<NoArguments>, _| {
                    let peer = candidate.peer_pubkey().to_string();
                    if !sh.current(generation, &peer) || !initiates(&peer, &local) {
                        return;
                    }
                    let inbox = sh.inboxes.lock().unwrap().get(&peer).cloned();
                    let Some(inbox) = inbox else { return };
                    let stream = candidate.open(receive_callback(
                        sh.clone(),
                        inbox.clone(),
                        peer.clone(),
                        topic,
                        generation,
                    ));
                    let _ = tx.try_send(((peer, topic), inbox, stream)); // Full queue drops/ closes this candidate's stream.
                },
                Blocking::FIXME,
            )
            .map_err(|_| anyhow::anyhow!("Topic already bound or invalid"))?;
        acceptors.push(acceptor);
    }
    // Presence callback only publishes a bounded key set. Admission is applied on this executor.
    let (presence_tx, mut presence) = watch::channel(Vec::<String>::new());
    let publish = move |graph: &dittolive_ditto::presence::PresenceGraph| {
        let mut peers: Vec<_> = graph
            .remote_peers
            .iter()
            .filter(|p| whiteboard_core::valid_key(&p.peer_key))
            .map(|p| p.peer_key.clone())
            .collect();
        peers.sort_by(|a, b| utf16_cmp(a, b));
        peers.dedup();
        peers.truncate(64);
        let _ = presence_tx.send(peers);
    };
    publish(&ditto.presence().graph());
    let observer = ditto.presence().register_observer(publish)?;
    let mut connects: JoinSet<(Key, Arc<Inbox>, Result<Stream<()>>)> = JoinSet::new();
    let mut connecting: BTreeMap<Key, tokio::task::AbortHandle> = BTreeMap::new();
    let mut workers: JoinSet<(Key, Arc<Inbox>)> = JoinSet::new();
    let mut running: BTreeMap<Key, tokio::task::AbortHandle> = BTreeMap::new();
    let mut retries: BTreeMap<Key, Retry> = BTreeMap::new();
    let mut interval = tokio::time::interval(Duration::from_millis(100));
    loop {
        tokio::select! {
            biased;
            _ = control.changed() => break,
            Some(peer) = reconnect.recv() => {
                if let Some(inbox) = shared.inboxes.lock().unwrap().get(&peer) {
                    inbox.broken.store(true, Ordering::Release);
                }
            }
            _ = interval.tick() => {
                let admitted = admitted(local, presence.borrow_and_update().clone().into_iter());
                *shared.admitted.write().unwrap() = admitted.clone();
                let old: Vec<_> = shared.inboxes.lock().unwrap().keys().cloned().collect();
                for peer in old {
                    let removed = !admitted.contains(&peer);
                    let broken = shared.inboxes.lock().unwrap().get(&peer)
                        .is_some_and(|inbox| inbox.broken.swap(false, Ordering::AcqRel));
                    if removed || broken {
                        for topic in [STATE, LIVE] {
                            let key = (peer.clone(), topic);
                            if let Some(handle) = running.remove(&key) { handle.abort(); }
                            if let Some(handle) = connecting.remove(&key) { handle.abort(); }
                            retries.insert(key, Retry { attempt: 1, at: Instant::now() + retry_delay(&peer, 1) });
                        }
                        shared.reliable.lock().unwrap().remove(&peer);
                        shared.live.lock().unwrap().remove(&peer);
                        shared.inboxes.lock().unwrap().remove(&peer);
                        let _ = events.try_send((generation, Event::Disconnected(peer)));
                    }
                }
                for peer in admitted {
                    shared.inboxes.lock().unwrap().entry(peer.clone())
                        .or_insert_with(|| Arc::new(Inbox::new()));
                    if !initiates(local, &peer) { continue; }
                    for topic in [STATE, LIVE] {
                        let key = (peer.clone(), topic);
                        if running.contains_key(&key) || connecting.contains_key(&key)
                            || retries.get(&key).is_some_and(|retry| Instant::now() < retry.at) {
                            continue;
                        }
                        let endpoint = endpoint.clone();
                        let sh = shared.clone();
                        let inbox = sh.inboxes.lock().unwrap()[&peer].clone();
                        let key2 = key.clone();
                        let handle = connects.spawn(async move {
                            let retained = inbox.clone();
                            let callback_peer = key2.0.clone();
                            let result = async {
                                let pubkey = PeerPubkey::from_str(&key2.0)
                                    .map_err(|_| anyhow::anyhow!("Invalid SDK peer key"))?;
                                let stream = endpoint.connect(pubkey, topic)
                                    .reliability(reliability(topic))
                                    .timeout_ms(10_000)
                                    .on_receive_factory(move || receive_callback(
                                        sh.clone(), inbox.clone(), callback_peer.clone(), topic, generation,
                                    ))
                                    .finish_async().await
                                    .map_err(|_| anyhow::anyhow!("Connection failed"))?;
                                Ok(stream)
                            }.await;
                            (key2, retained, result)
                        });
                        connecting.insert(key, handle);
                    }
                }
            }
            Some(result) = connects.join_next() => {
                if let Ok((key, inbox, result)) = result {
                    if !shared.same_inbox(&key.0, &inbox) { continue; }
                    connecting.remove(&key);
                    match result {
                        Ok(stream) => { let _ = installed_tx.try_send((key, inbox, stream)); }
                        Err(_) => {
                            let attempt = retries.get(&key).map_or(1, |retry| retry.attempt.saturating_add(1));
                            let at = Instant::now() + retry_delay(&key.0, attempt);
                            retries.insert(key, Retry { attempt, at });
                        }
                    }
                }
            }
            Some((key, inbox, stream)) = installed.recv() => {
                if !shared.same_inbox(&key.0, &inbox) || !shared.current(generation, &key.0)
                    || running.contains_key(&key) {
                    drop(stream);
                    continue;
                }
                retries.remove(&key);
                let (topic, peer) = (key.1, key.0.clone());
                let (tx, rx) = mpsc::channel(64);
                let live = Arc::new(DropOldest::new(2));
                if topic == STATE {
                    shared.reliable.lock().unwrap().insert(peer.clone(), ReliableQueue {
                        tx, budget: Arc::new(Semaphore::new(2 * 1024 * 1024)),
                    });
                    if events.try_send((generation, Event::Connected(peer.clone()))).is_err() {
                        inbox.broken.store(true, Ordering::Release);
                        drop(stream);
                        continue;
                    }
                } else {
                    shared.live.lock().unwrap().insert(peer.clone(), live.clone());
                }
                let sh = shared.clone();
                let key2 = key.clone();
                let local = local.to_owned();
                let handle = workers.spawn(async move {
                    let context = StreamContext { topic, local, peer, shared: sh, generation };
                    stream_worker(stream, rx, live, context).await;
                    (key2, inbox)
                });
                running.insert(key, handle);
            }
            Some(result) = workers.join_next() => {
                if let Ok((key, inbox)) = result {
                    if !shared.same_inbox(&key.0, &inbox) { continue; }
                    running.remove(&key);
                    inbox.broken.store(true, Ordering::Release);
                }
            }
        }
    }
    // Close admission first. Dropping futures cancels connect; dropping all Stream handles closes.
    let _ = shared.generation.compare_exchange(
        generation,
        generation + 1,
        Ordering::AcqRel,
        Ordering::Acquire,
    );
    shared.clear();
    observer.cancel();
    drop(observer);
    drop(acceptors);
    connects.abort_all();
    workers.abort_all();
    while connects.join_next().await.is_some() {}
    while workers.join_next().await.is_some() {}
    while let Ok((_, _, stream)) = installed.try_recv() {
        drop(stream)
    }
    Ok(())
}
struct StreamContext {
    topic: &'static str,
    local: String,
    peer: String,
    shared: Arc<Shared>,
    generation: u64,
}
async fn stream_worker(
    stream: Stream<()>,
    mut reliable: mpsc::Receiver<Packet>,
    live: Arc<DropOldest<Vec<u8>>>,
    context: StreamContext,
) {
    let StreamContext {
        topic,
        local,
        peer,
        shared,
        generation,
    } = context;
    let mut closed = stream.closed();
    let mut interval = tokio::time::interval(Duration::from_millis(8));
    'outer: loop {
        let bytes = tokio::select! {_=&mut closed=>break,packet=reliable.recv(),if topic==STATE=>match packet{Some(p)=>p.bytes,None=>break},_=interval.tick(),if topic==LIVE=>{let Some(b)=live.pop()else{continue};b}};
        if !shared.current(generation, &peer) {
            break;
        }
        let frames = if topic == LIVE {
            if bytes.len() > stream.max_send_size() || bytes.len() > protocol::LIVE_LIMIT {
                continue;
            }
            vec![bytes]
        } else {
            let Ok(frames) = protocol::reliable_frames(
                bytes,
                stream.max_send_size(),
                &local,
                1,
                0,
                &uuid::Uuid::new_v4().to_string(),
            ) else {
                break;
            };
            frames
        };
        for frame in frames {
            if frame.len() > stream.max_send_size() {
                break 'outer;
            }
            let handle = stream.message(Payload::from(frame)).send();
            let status = tokio::select! {_=&mut closed=>{let _=handle.cancel();break 'outer},status=tokio::time::timeout(Duration::from_secs(30),handle.changed())=>status};
            if !matches!(status, Ok(SendStatus::Sent)) {
                let _ = handle.cancel();
                break 'outer;
            }
        }
    }
    // close(()) initiates closure when this is the last handle. closed() alone never does.
    if let Ok(future) = stream.close(()) {
        let _ = tokio::time::timeout(Duration::from_secs(2), future).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sdk_handles_satisfy_runtime_threading_contract() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Ditto>();
        send_sync::<Stream<()>>();
        send_sync::<dittolive_ditto::preview::datastreams::Endpoint>();
    }
}
